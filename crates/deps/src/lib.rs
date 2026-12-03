//! A kit's dependencies: kits from git, pinned to one commit, or from a folder on this machine.
//!
//! `kit.lock` pins each kit from git by the hash of its files, and nothing changes it but
//! `fennec update`. Fetching a kit runs nothing of it (see `git.rs`): a kit has no install or build
//! scripts. A fetched kit is kept whole in the store, `~/.fennec/kits/<entry>/`, written once and
//! renamed into place, so the network is only needed when a kit pinned isn't there yet. An entry
//! is named by the hash of the address, commit and folder it was fetched from with its files'
//! hash, so a kit fetched for one address is never found for a `kit.lock` line naming another.
//!
//! A kit from a path isn't pinned: it's work in progress, like an engine beside a game, and a pin
//! would break at every save. A kit with path dependencies can't be published to the Den, so they
//! never reach anyone else's tree.
//!
//! Dependencies of dependencies are followed, and `kit.lock` pins all of them, one kit to a name.

mod git;
mod lock;
pub mod manifest;
mod plain;

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use fennec_blake3::Hash;
pub use lock::{Holding, Pin, holds, pins, with_holds, with_pins};
pub use manifest::{Dependency, Manifest, Source, valid_name};
pub use plain::{plain, plain_text};

/// A kit's files, by their path from its folder, like `kit.toml` and `src/shapes.fen`.
pub type Files = BTreeMap<String, Vec<u8>>;

/// The hash a kit is pinned by: of each of its files' path and bytes, in order of path.
pub fn hash_of(files: &Files) -> Hash {
    let mut hasher = fennec_blake3::Hasher::new();
    hasher.update(b"fennec kit files 1\n");
    for (path, bytes) in files {
        hasher.update(&(path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hasher.finalize()
}

/// The name of a kit's entry in the store: the hash of the address, commit and folder it was
/// fetched from, with its files' hash. Its files alone would name it for any address: a
/// `kit.lock` line naming the reviewed repository, with another kit's hash, would find that kit
/// and hand it what the reviewed one holds (#2809).
fn entry_of(pin: &Pin) -> Hash {
    let mut hasher = fennec_blake3::Hasher::new();
    hasher.update(b"fennec kit entry 1\n");
    for part in [pin.url.as_str(), pin.commit.as_str(), pin.folder.as_deref().unwrap_or_default()] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    // A folder named "" and none at all are told apart.
    hasher.update(&[u8::from(pin.folder.is_some())]);
    hasher.update(pin.hash.as_bytes());
    hasher.finalize()
}

/// Two of these paths that a Mac or Windows would take as one, as `src/A.fen` and `src/a.fen`, or
/// `src/Shapes/box.fen` and `src/shapes/ball.fen`, whose folders would merge: any two that differ
/// only by case, in the file's name or a folder's.
pub(crate) fn same_but_for_case<'p>(paths: impl Iterator<Item = &'p str>) -> Option<(String, String)> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for path in paths {
        // Each folder on the way, then the file.
        let ends = path.match_indices('/').map(|(at, _)| at).chain([path.len()]);
        for end in ends {
            let Some(part) = path.get(..end) else { continue };
            match seen.get(&part.to_lowercase()) {
                Some(had) if *had != part => return Some(((*had).to_owned(), part.to_owned())),
                Some(_) => {}
                None => {
                    seen.insert(part.to_lowercase(), part);
                }
            }
        }
    }
    None
}

/// A file beside a fetch's scratch folder, `work`, locked for as long as the fetch goes on.
fn held_while_fetching(work: &Path) -> Result<std::fs::File, String> {
    let at = work.with_extension("held");
    if let Some(folder) = at.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|err| format!("couldn't make {}: {err}", folder.display()))?;
    }
    let file = std::fs::File::create(&at).map_err(|err| format!("couldn't make {}: {err}", at.display()))?;
    file.lock().map_err(|err| format!("couldn't hold {}: {err}", at.display()))?;
    Ok(file)
}

/// How old a fetch's scratch folder with nothing held beside it is before it's taken as left over:
/// one from a `fennec` before fetches were held.
const LEFT_SINCE: std::time::Duration = std::time::Duration::from_hours(24);

/// Takes away what fetches that were stopped left in `works`: a folder whose fetch nothing holds
/// any longer, since the process that held it ended.
fn sweep(works: &Path) {
    let Ok(entries) = std::fs::read_dir(works) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let named = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if !named.starts_with("fetch-") {
            continue;
        }
        if path.extension().is_some_and(|extension| extension == "held") {
            let Ok(file) = std::fs::File::open(&path) else { continue };
            if file.try_lock().is_ok() {
                let _ = std::fs::remove_dir_all(path.with_extension(""));
                let _ = std::fs::remove_file(&path);
            }
        } else if path.is_dir() && !path.with_extension("held").exists() {
            let old = entry
                .metadata()
                .and_then(|about| about.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > LEFT_SINCE);
            if old {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

/// Whether `path` is a module's, a `.fen` file's, with a name outside ASCII in it. A module's file
/// and folders are its name, and Fennec's names are ASCII. Any other file, like data under `src`
/// that `embed_folder` takes, keeps its name as it is.
fn module_outside_ascii(path: &str) -> bool {
    // In any case, as a Mac or Windows finds `lib.FEN` as `lib.fen`.
    !path.is_ascii()
        && Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("fen"))
}

/// What's wrong when the files written to `folder` don't read back as `files`, byte for byte:
/// the names this machine kept otherwise, or `None` when they all came back as they went in.
fn kept_otherwise(files: &Files, folder: &Path) -> Option<String> {
    let Some(read) = read_files(folder) else {
        return Some(format!("couldn't read back the kit written to {}", folder.display()));
    };
    if read == *files {
        return None;
    }
    let lost: Vec<&str> = files.keys().filter(|path| !read.contains_key(*path)).map(String::as_str).collect();
    let made: Vec<&str> = read.keys().filter(|path| !files.contains_key(*path)).map(String::as_str).collect();
    let mut what = Vec::new();
    if !lost.is_empty() {
        what.push(format!("{} didn't come back as written", lost.join(", ")));
    }
    if !made.is_empty() {
        what.push(format!("{} came back, which wasn't written", made.join(", ")));
    }
    if what.is_empty() {
        what.push("its files didn't read back as they were written".to_owned());
    }
    Some(format!(
        "this machine doesn't keep the kit's file names as they are, so it can't be kept here as it's pinned: {}",
        what.join(", and ")
    ))
}

/// A dependency, and where its files are on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The name it's imported by.
    pub name: String,
    /// Its folder: the one that holds its `kit.toml`.
    pub folder: PathBuf,
    /// What `kit.lock` pins it to, when it's from git.
    pub pin: Option<Pin>,
    /// The kits it names in its own `kit.toml`, which are the only ones it can import.
    pub uses: Vec<String>,
}

/// The kits in the store, and whether fetching any that are missing is allowed.
#[derive(Clone, Debug)]
pub struct Kits {
    home: PathBuf,
    offline: bool,
    /// Whether a kit fetched from git may name another by `file://`, which only fennec-deps' own
    /// tests ask for: see `with_local_git_chains`.
    local_git_chains: bool,
    /// How many bytes a kit fetched from git may come to: `MOST_BYTES`, but for tests.
    most_bytes: u64,
    /// How long a fetch may go with nothing coming: `STALL`, but for tests.
    stall: std::time::Duration,
    /// Whether this is for loading a program, which never fetches: only `fennec fetch` and
    /// `fennec update` reach the network. See `for_loading`.
    loading: bool,
}

/// What the store holds for a pin.
enum Kept {
    /// Nothing.
    Absent,
    /// The kit, whole: its files hash to the pin.
    Whole,
    /// A folder whose files don't hash to the pin: changed since it was fetched.
    Changed,
}

/// How many bytes a kit's files fetched from git may come to, all told: far more than any kit's
/// source, and little enough that reading them can't take the machine's memory.
pub const MOST_BYTES: u64 = 256 << 20;

/// How long a fetch may go with nothing coming before it's stopped: long enough for a slow host
/// to find a commit, and short enough that a host that never answers doesn't hold a command.
pub const STALL: std::time::Duration = std::time::Duration::from_secs(60);

/// Finds a kit from git, by its name, address, commit and folder: its pin and its folder in the
/// store.
type Resolve<'r> = &'r mut dyn FnMut(&str, &str, &str, Option<&str>) -> Result<(Pin, PathBuf), String>;

/// How many fetches this process has made, for naming each one's scratch folder.
static FETCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Who named a dependency, for following theirs: the kit's folder, its name for messages, and
/// whether it came from git, where a path means nothing.
struct Named {
    folder: PathBuf,
    by: String,
    from_git: bool,
}

impl Kits {
    /// The store in the Fennec folder `home`. Offline, a kit that isn't there is an error rather
    /// than fetched.
    pub fn new(home: &Path, offline: bool) -> Self {
        Kits {
            home: home.to_path_buf(),
            offline,
            local_git_chains: false,
            most_bytes: MOST_BYTES,
            stall: STALL,
            loading: false,
        }
    }

    /// The store in this machine's Fennec folder, which fetches nothing with `FENNEC_OFFLINE` set
    /// (as the launcher sets it for `--offline`). None with no home folder to keep it in.
    pub fn of_this_machine() -> Option<Self> {
        let home = fennec_build::fennec_home()?;
        Some(Kits::new(&home, std::env::var_os("FENNEC_OFFLINE").is_some()))
    }

    /// This store, letting a kit fetched from git name another by `file://`. Only fennec-deps' own
    /// tests use it: a test can't serve a repository over https or ssh, and without it nothing
    /// would test pinning a git kit's own git dependency. It's a call, not a setting or a Cargo
    /// feature, so nothing a user or a build sets can turn it on: `fennec` never makes this call,
    /// and a feature turned on for tests would reach the `fennec` its CLI tests run too.
    #[must_use]
    pub fn with_local_git_chains(mut self) -> Self {
        self.local_git_chains = true;
        self
    }

    /// This store, for loading a program: it never fetches. Opening a project, checking it or
    /// running it reaches no host the repository names; `fennec fetch` gets what `kit.lock` pins,
    /// and `fennec update` moves the pins.
    #[must_use]
    pub fn for_loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// What the store holds for this pin, its files hashed as they are now: a kit changed in the
    /// store, by a tool or by hand, isn't the one pinned.
    fn kept(&self, pin: &Pin) -> Kept {
        let at = self.stored(pin);
        if !at.is_dir() {
            return Kept::Absent;
        }
        match read_files(&at) {
            Some(files) if hash_of(&files) == pin.hash => Kept::Whole,
            _ => Kept::Changed,
        }
    }

    /// Takes a kit that changed in the store out of it, so it's fetched again whole.
    fn take_out(&self, pin: &Pin) -> Result<(), String> {
        let at = self.stored(pin);
        std::fs::remove_dir_all(&at)
            .map_err(|err| format!("couldn't take {} out of the store: {err}", at.display()))
    }

    /// This store, taking kits from git of at most `most` bytes, for tests that can't commit
    /// `MOST_BYTES` of files. Like `with_local_git_chains`, it's a call, which `fennec` never makes.
    #[must_use]
    pub fn with_most_bytes(mut self, most: u64) -> Self {
        self.most_bytes = most;
        self
    }

    /// This store, stopping a fetch that has had nothing for `stall`, for tests that can't wait
    /// `STALL`. Like `with_local_git_chains`, it's a call, which `fennec` never makes.
    #[must_use]
    pub fn with_stall(mut self, stall: std::time::Duration) -> Self {
        self.stall = stall;
        self
    }

    /// Where the kit this pins is kept: under its address, commit and folder with its files'
    /// hash, so it's found only for a pin naming where it was fetched from.
    pub fn stored(&self, pin: &Pin) -> PathBuf {
        self.home.join("kits").join(entry_of(pin).to_hex())
    }

    /// Every dependency of the kit at `root`, as `kit.lock` pins them, fetching any pinned kit
    /// that isn't in the store yet.
    ///
    /// # Errors
    ///
    /// When `kit.toml` names a kit `kit.lock` doesn't pin, or pins elsewhere, which `fennec update`
    /// fixes, and when a kit fetched isn't the one pinned.
    pub fn ensure(&self, root: &Path) -> Result<Vec<Found>, String> {
        let pinned = pins(&std::fs::read_to_string(root.join("kit.lock")).unwrap_or_default())?;
        walk(root, self.local_git_chains, &mut |name, url, commit, folder| {
            let wanted = lock::shown(url, commit, folder);
            let pin = pinned.iter().find(|pin| pin.name == name).ok_or_else(|| {
                format!("kit.toml names `{name}` from {wanted}, which kit.lock doesn't pin yet: `fennec update` fetches it and pins it")
            })?;
            if !pin.is(url, commit, folder) {
                return Err(format!(
                    "kit.toml asks for `{name}` from {wanted}, and kit.lock pins {}: `fennec update` moves the pin",
                    pin.shown()
                ));
            }
            let at = self.stored(pin);
            let kept = self.kept(pin);
            if matches!(kept, Kept::Changed) {
                if self.loading || self.offline {
                    return Err(format!(
                        "the kit `{name}` kept at {} isn't what kit.lock pins: its files changed after it was fetched, so it isn't built; `fennec fetch` fetches it again",
                        at.display()
                    ));
                }
                self.take_out(pin)?;
            }
            if !matches!(kept, Kept::Whole) {
                let files = self.fetch(name, url, commit, folder)?;
                let hash = hash_of(&files);
                if hash != pin.hash {
                    return Err(format!(
                        "what {wanted} has for `{name}` isn't what kit.lock pinned: its files' hash is {}, and kit.lock's is {}; kit.lock's line, or the repository's history, may have been changed",
                        hash.to_hex(),
                        pin.hash.to_hex()
                    ));
                }
                self.store(pin, &files)?;
            }
            Ok((pin.clone(), at))
        })
    }

    /// `fennec update`: pins every dependency from git to the commit `kit.toml` names, fetching
    /// the ones not fetched yet, and writes `kit.lock`. Gives back what changed, with each file a
    /// moved pin changes.
    ///
    /// # Errors
    ///
    /// When a kit can't be fetched or read, or `kit.lock` can't be written.
    pub fn update(&self, root: &Path) -> Result<String, String> {
        let lock_path = root.join("kit.lock");
        let lock_text = std::fs::read_to_string(&lock_path).unwrap_or_default();
        let before = pins(&lock_text)?;
        let found = walk(root, self.local_git_chains, &mut |name, url, commit, folder| {
            if let Some(pin) = before.iter().find(|pin| pin.name == name && pin.is(url, commit, folder)) {
                match self.kept(pin) {
                    Kept::Whole => return Ok((pin.clone(), self.stored(pin))),
                    Kept::Changed => self.take_out(pin)?,
                    Kept::Absent => {}
                }
            }
            let files = self.fetch(name, url, commit, folder)?;
            let pin = Pin {
                name: name.to_owned(),
                hash: hash_of(&files),
                url: url.to_owned(),
                commit: commit.to_owned(),
                folder: folder.map(str::to_owned),
            };
            let at = self.store(&pin, &files)?;
            Ok((pin, at))
        })?;
        let after: Vec<Pin> = found.into_iter().filter_map(|found| found.pin).collect();
        let mut said = String::new();
        for pin in &after {
            match before.iter().find(|old| old.name == pin.name) {
                None => {
                    let count = read_files(&self.stored(pin)).map(|files| files.len()).unwrap_or_default();
                    {
                        let _ = writeln!(
                            said,
                            "kit.lock: `{}` pinned to {}, {count} files",
                            pin.name,
                            pin.shown()
                        );
                    };
                }
                Some(old) if old == pin => {}
                Some(old) => said.push_str(&self.moved(old, pin)),
            }
        }
        for old in before.iter().filter(|old| !after.iter().any(|pin| pin.name == old.name)) {
            {
                let _ = writeln!(
                    said,
                    "kit.lock: `{}` isn't a dependency any more, so it's no longer pinned",
                    old.name
                );
            };
        }
        if said.is_empty() {
            return Ok(if after.is_empty() {
                "there are no dependencies from git to pin\n".to_owned()
            } else {
                "kit.lock pins every dependency already\n".to_owned()
            });
        }
        fennec_dist::write_kit_file(&lock_path, &with_pins(&lock_text, &after))?;
        Ok(said)
    }

    /// What moving a pin changes: a line for the pin, then one for each file.
    fn moved(&self, old: &Pin, new: &Pin) -> String {
        let mut said = format!("kit.lock: `{}` {} → {}\n", new.name, old.shown(), new.shown());
        let (Some(before), Some(after)) = (read_files(&self.stored(old)), read_files(&self.stored(new)))
        else {
            return said;
        };
        for (path, bytes) in &after {
            match before.get(path) {
                None => {
                    let _ = writeln!(said, "  added {path}");
                }
                Some(was) if was != bytes => {
                    let _ = writeln!(said, "  changed {path}");
                }
                Some(_) => {}
            }
        }
        for path in before.keys().filter(|path| !after.contains_key(*path)) {
            {
                let _ = writeln!(said, "  removed {path}");
            };
        }
        said
    }

    /// Fetches a kit from git, unless fetching is off.
    fn fetch(&self, name: &str, url: &str, commit: &str, folder: Option<&str>) -> Result<Files, String> {
        let place = lock::shown(url, commit, folder);
        if self.loading {
            return Err(format!(
                "`{name}` from {place} isn't on this machine yet: `fennec fetch` fetches every kit kit.lock pins"
            ));
        }
        if self.offline {
            return Err(format!(
                "`{name}` from {place} isn't on this machine yet, and fetching is off (`--offline` or FENNEC_OFFLINE)"
            ));
        }
        let works = self.home.join("work");
        sweep(&works);
        let count = FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let work = works.join(format!("fetch-{}-{count}", std::process::id()));
        // Held while the fetch goes on, and let go of when this process ends however it ends, so a
        // later fetch can tell that this one's folder is left over and take it away.
        let held = held_while_fetching(&work)?;
        let bounds = git::Bounds { most: self.most_bytes, stall: self.stall };
        let fetched = git::fetch(url, commit, folder, &work, bounds)
            .map_err(|err| format!("couldn't fetch `{name}`: {err}"));
        drop(held);
        let _ = std::fs::remove_file(work.with_extension("held"));
        fetched
    }

    /// Keeps a kit's files, fetched from where `pin` says, in the store, written whole and renamed
    /// into place, giving back its folder there.
    fn store(&self, pin: &Pin, files: &Files) -> Result<PathBuf, String> {
        let at = self.stored(pin);
        match self.kept(pin) {
            Kept::Whole => return Ok(at),
            Kept::Changed => self.take_out(pin)?,
            Kept::Absent => {}
        }
        if let Some(path) = files.keys().find(|path| module_outside_ascii(path)) {
            return Err(format!("a kit's modules are named in ASCII, and {path} isn't"));
        }
        if let Some((one, other)) = same_but_for_case(files.keys().map(String::as_str)) {
            return Err(format!("a kit can't have both {one} and {other}, which differ only by case"));
        }
        let partial = at.with_extension(format!("partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&partial);
        for (path, bytes) in files {
            let relative = Path::new(path);
            if !relative.components().all(|part| matches!(part, Component::Normal(_))) {
                return Err(format!("a kit's file can't be at `{path}`"));
            }
            let file = partial.join(relative);
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)
                    .map_err(|err| format!("couldn't make {}: {err}", folder.display()))?;
            }
            std::fs::write(&file, bytes)
                .map_err(|err| format!("couldn't write {}: {err}", file.display()))?;
        }
        // Read back as this machine keeps it: one that takes two names as one, as a Mac takes two
        // spellings of `été`, or that keeps a name spelled another way, would never load the kit
        // as pinned.
        if let Some(said) = kept_otherwise(files, &partial) {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(said);
        }
        match std::fs::rename(&partial, &at) {
            Ok(()) => Ok(at),
            // Another command stored the same kit first, which has the same files.
            Err(_) if at.is_dir() => {
                let _ = std::fs::remove_dir_all(&partial);
                Ok(at)
            }
            Err(err) => Err(format!("couldn't keep the kit in {}: {err}", at.display())),
        }
    }
}

/// Follows the dependencies of the kit at `root`, and theirs, giving each once. `resolve` finds
/// a kit from git: its pin and its folder in the store.
///
/// What the user's own disk holds may name what else is on it: the kit at `root`, and a kit it
/// names by a path, and theirs. A kit fetched from git, and everything it names, may name neither
/// a path nor a `file://` repository: one could carry a bare repository and name it, or point at
/// any repository of the user's, and have it fetched into the build. `local_git_chains` lets a
/// `file://` through for fennec-deps' own tests.
fn walk(root: &Path, local_git_chains: bool, resolve: Resolve<'_>) -> Result<Vec<Found>, String> {
    // Each kit found, with where it's from and which kit named it there.
    let mut found: Vec<(Found, String, String)> = Vec::new();
    let mut queue: VecDeque<(Dependency, Named)> = VecDeque::new();
    let first = Named { folder: root.to_path_buf(), by: "this kit".to_owned(), from_git: false };
    follow(&first, &manifest_of(root)?, &mut queue);
    while let Some((dependency, named)) = queue.pop_front() {
        let name = dependency.name.as_str();
        let (place, folder, pin) = match &dependency.source {
            Source::Git { url, commit, folder } => {
                if named.from_git && url.starts_with("file://") && !local_git_chains {
                    return Err(format!(
                        "{} is from git, and names `{name}` at `{url}`, a repository on this machine: a kit fetched from git names others only by `https://`, `ssh://` or `git@host:path`",
                        named.by
                    ));
                }
                let place = lock::shown(url, commit, folder.as_deref());
                if seen(&found, name, (&place, &named.by))? {
                    continue;
                }
                let (pin, at) = resolve(name, url, commit, folder.as_deref())?;
                (place, at, Some(pin))
            }
            Source::Path(path) => {
                if named.from_git {
                    return Err(format!(
                        "`{name}` comes from the path `{path}`, and {} that names it is from git, where a path means nothing",
                        named.by
                    ));
                }
                let folder = named.folder.join(path);
                let folder = folder.canonicalize().map(|found| plain(&found)).map_err(|err| {
                    format!("{} names `{name}` at {}, which isn't there: {err}", named.by, folder.display())
                })?;
                let place = folder.display().to_string();
                if seen(&found, name, (&place, &named.by))? {
                    continue;
                }
                (place, folder, None)
            }
        };
        let manifest =
            manifest_of(&folder).map_err(|err| format!("`{name}`, which {} names: {err}", named.by))?;
        let by = format!("`{name}`");
        follow(&Named { folder: folder.clone(), by, from_git: pin.is_some() }, &manifest, &mut queue);
        let uses = manifest.dependencies.iter().map(|used| used.name.clone()).collect();
        found.push((Found { name: name.to_owned(), folder, pin, uses }, place, named.by));
    }
    Ok(found.into_iter().map(|(found, ..)| found).collect())
}

/// Where a kit comes from, as `kit.lock`'s `holds` lines record it beside what it holds: its
/// repository's address, with its folder there, for a kit from git, or its folder from the
/// program's own kit's for one from a path. A kit from elsewhere under the same name holds nothing
/// until its grants are accepted again.
#[must_use]
pub fn source_of(kit: &Found, root: &Path) -> String {
    // A line is words apart, so a space in a name is written escaped, and so is the escape.
    let escaped = |text: &str| text.replace('%', "%25").replace(' ', "%20");
    if let Some(pin) = &kit.pin {
        // The folder is a word of its own: an address may hold any mark that could join them.
        let folder =
            pin.folder.as_deref().map(|folder| format!(" folder:{}", escaped(folder))).unwrap_or_default();
        return format!("git:{}{folder}", escaped(&pin.url));
    }
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (from, to) = (canonical(root), canonical(&kit.folder));
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = std::iter::repeat_n("..".to_owned(), from.len() - shared).collect();
    parts.extend(to.iter().skip(shared).map(|part| part.as_os_str().to_string_lossy().into_owned()));
    let relative = if parts.is_empty() { ".".to_owned() } else { parts.join("/") };
    format!("path:{}", escaped(&relative))
}

/// Puts the dependencies a kit names on the queue.
fn follow(named: &Named, manifest: &Manifest, queue: &mut VecDeque<(Dependency, Named)>) {
    for dependency in &manifest.dependencies {
        let copy = Named { folder: named.folder.clone(), by: named.by.clone(), from_git: named.from_git };
        queue.push_back((dependency.clone(), copy));
    }
}

/// Whether a kit named `name` was found already, from `place`, which the kit `by` names it from.
/// One from elsewhere is an error, saying which kit names each (#3004).
fn seen(found: &[(Found, String, String)], name: &str, (place, by): (&str, &str)) -> Result<bool, String> {
    match found.iter().find(|(found, ..)| found.name == name) {
        Some((_, had, _)) if had == place => Ok(true),
        Some((_, had, had_by)) => Err(format!(
            "two kits are named `{name}`: {had_by} names one from {had}, and {by} names one from {place}; a kit's dependencies can have only one kit of a name"
        )),
        None => Ok(false),
    }
}

/// The kit.toml in `folder`.
fn manifest_of(folder: &Path) -> Result<Manifest, String> {
    let path = folder.join("kit.toml");
    let text =
        std::fs::read_to_string(&path).map_err(|err| format!("couldn't read {}: {err}", path.display()))?;
    Manifest::parse(&text).map_err(|errors| {
        let said: Vec<String> = errors.into_iter().map(|error| error.message).collect();
        format!("{}: {}", path.display(), said.join("; "))
    })
}

/// A kit's files in a folder of the store, by their path from it.
fn read_files(folder: &Path) -> Option<Files> {
    fn walk(folder: &Path, prefix: &str, files: &mut Files) -> Option<()> {
        for item in std::fs::read_dir(folder).ok()?.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if item.file_type().ok()?.is_dir() {
                walk(&item.path(), &path, files)?;
            } else {
                files.insert(path, std::fs::read(item.path()).ok()?);
            }
        }
        Some(())
    }
    let mut files = Files::new();
    walk(folder, "", &mut files)?;
    Some(files)
}
