//! Kits from git and from paths: pinned in kit.lock, kept in the store, and fetched without running
//! anything, in repositories made for each test.

#[cfg(test)]
mod deps {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use fennec_deps::{Kits, pins};

    /// A fresh folder for one test.
    fn folder(name: &str) -> fennec_temp::Temp {
        let dir = std::env::temp_dir().join(format!("fennec-deps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // As `git` takes it: on Windows, not in the verbatim form `canonicalize` gives.
        fennec_temp::Temp::at(fennec_deps::plain(&dir.canonicalize().unwrap()))
    }

    fn git(repository: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repository)
            .args([
                "-c",
                "user.name=Fennec",
                "-c",
                "user.email=fennec@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A repository with the files given, committed, and the commit's hash.
    fn committed(dir: &Path, files: &[(&str, &str)]) -> String {
        std::fs::create_dir_all(dir).unwrap();
        if !dir.join(".git").exists() {
            git(dir, &["init", "--quiet", "--initial-branch=main"]);
        }
        commit(dir, files)
    }

    fn commit(dir: &Path, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            write(&dir.join(path), text);
        }
        git(dir, &["add", "--all"]);
        git(dir, &["commit", "--quiet", "--allow-empty", "-m", "a change"]);
        git(dir, &["rev-parse", "HEAD"])
    }

    fn kit_toml(name: &str, dependencies: &str) -> String {
        format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n\n[dependencies]\n{dependencies}"
        )
    }

    /// A folder's address for git: `file:///C:/...` on Windows, `file:///...` elsewhere.
    fn file_url(path: &Path) -> String {
        let path = path.display().to_string().replace('\\', "/");
        let path = path.strip_prefix("//?/").unwrap_or(&path);
        if path.starts_with('/') { format!("file://{path}") } else { format!("file:///{path}") }
    }

    fn from_git(name: &str, repository: &Path, commit: &str) -> String {
        format!("{name} = {{ git = \"{}\", commit = \"{commit}\" }}\n", file_url(repository))
    }

    /// A kit named `game` depending on what's given.
    fn game(dir: &Path, dependencies: &str) -> PathBuf {
        let root = dir.join("game");
        write(&root.join("kit.toml"), &kit_toml("game", dependencies));
        write(&root.join("src/main.fen"), "def main():\n    pass\n");
        root
    }

    /// The physics kit, with a file beside it that a kit doesn't take.
    fn physics(dir: &Path) -> (PathBuf, String) {
        let repository = dir.join("physics");
        let commit = committed(
            &repository,
            &[
                ("kit.toml", &kit_toml("physics", "")),
                ("src/lib.fen", "export def gravity() -> float:\n    return 9.8\n"),
                ("README.md", "not part of the kit\n"),
            ],
        );
        (repository, commit)
    }

    #[test]
    fn a_kit_from_git_is_pinned_by_hash_and_kept_whole_in_the_store() {
        let dir = folder("pinned");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let kits = Kits::new(&dir.join("home"), false);

        let unpinned = kits.ensure(&root).unwrap_err();
        assert!(unpinned.contains("kit.lock doesn't pin yet: `fennec update` fetches it"), "{unpinned}");

        let said = kits.update(&root).unwrap();
        assert!(said.starts_with("kit.lock: `physics` pinned to file://"), "{said}");
        assert!(said.ends_with(", 2 files\n"), "only kit.toml and src: {said}");
        let lock = std::fs::read_to_string(root.join("kit.lock")).unwrap();
        let pinned = pins(&lock).unwrap();
        assert_eq!(pinned.len(), 1);
        let pin = pinned.first().unwrap();
        assert_eq!((pin.name.as_str(), pin.commit.as_str()), ("physics", commit.as_str()));
        assert!(lock.starts_with("# What this kit builds with, by hash."), "{lock}");

        let stored = kits.stored(pin);
        assert!(stored.join("kit.toml").is_file() && stored.join("src/lib.fen").is_file());
        assert!(!stored.join("README.md").exists());

        let found = kits.ensure(&root).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found.first().map(|found| &found.folder), Some(&stored));
        assert_eq!(kits.update(&root).unwrap(), "kit.lock pins every dependency already\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn moving_a_commit_needs_fennec_update_which_says_what_changed() {
        let dir = folder("moved");
        let (repository, first) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &first));
        let kits = Kits::new(&dir.join("home"), false);
        kits.update(&root).unwrap();

        let second = commit(
            &repository,
            &[
                ("src/lib.fen", "export def gravity() -> float:\n    return 9.81\n"),
                ("src/more.fen", "export def drag() -> float:\n    return 0.1\n"),
            ],
        );
        write(&root.join("kit.toml"), &kit_toml("game", &from_git("physics", &repository, &second)));
        let stale = kits.ensure(&root).unwrap_err();
        assert!(stale.contains("and kit.lock pins"), "{stale}");
        assert!(stale.ends_with("`fennec update` moves the pin"), "{stale}");

        let said = kits.update(&root).unwrap();
        let short = |commit: &str| commit.get(..12).unwrap().to_owned();
        assert!(said.contains(&format!("at {} → ", short(&first))), "{said}");
        assert!(said.contains(&format!("at {}\n", short(&second))), "{said}");
        assert!(
            said.contains("  changed src/lib.fen\n") && said.contains("  added src/more.fen\n"),
            "{said}"
        );
        assert_eq!(said.lines().count(), 3, "{said}");
        assert_eq!(kits.ensure(&root).unwrap().len(), 1);

        // Taken out of kit.toml, it's taken out of kit.lock.
        write(&root.join("kit.toml"), &kit_toml("game", ""));
        assert_eq!(
            kits.update(&root).unwrap(),
            "kit.lock: `physics` isn't a dependency any more, so it's no longer pinned\n"
        );
        assert_eq!(pins(&std::fs::read_to_string(root.join("kit.lock")).unwrap()).unwrap(), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Loading a program never fetches: a kit kit.lock pins that isn't here says to run
    /// `fennec fetch`, which fetches it. And a kit in the store whose files changed after it was
    /// fetched, as a tool editing it would leave it, isn't the one pinned: loading refuses it, naming
    /// it, and `fennec fetch` or `fennec update` fetches it again whole.
    #[test]
    fn loading_fetches_nothing_and_a_kit_changed_in_the_store_is_refused() {
        let dir = folder("changed");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let home = dir.join("home");
        Kits::new(&home, false).update(&root).unwrap();
        let loading = Kits::new(&home, false).for_loading();
        let found = loading.ensure(&root).unwrap();
        let stored = found[0].folder.join("src/lib.fen");
        let pinned = std::fs::read_to_string(&stored).unwrap();
        std::fs::write(&stored, pinned.replace("9.8", "1.0")).unwrap();
        let changed = loading.ensure(&root).unwrap_err();
        assert!(
            changed.contains("the kit `physics` kept at") && changed.contains("isn't what kit.lock pins"),
            "{changed}"
        );
        assert!(changed.contains("`fennec fetch` fetches it again"), "{changed}");
        // Fetching puts it back whole, and loading takes it.
        Kits::new(&home, false).ensure(&root).unwrap();
        assert_eq!(std::fs::read_to_string(&stored).unwrap(), pinned);
        assert_eq!(loading.ensure(&root).unwrap().len(), 1);
        // So does `fennec update`, with kit.lock already pinning it.
        std::fs::write(&stored, "changed\n").unwrap();
        Kits::new(&home, false).update(&root).unwrap();
        assert_eq!(std::fs::read_to_string(&stored).unwrap(), pinned);
        // A kit that isn't here at all isn't fetched by loading.
        std::fs::remove_dir_all(home.join("kits")).unwrap();
        let missing = loading.ensure(&root).unwrap_err();
        assert!(missing.contains("isn't on this machine yet: `fennec fetch` fetches every kit"), "{missing}");
        assert!(!home.join("kits").exists(), "loading fetched a kit");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn offline_a_kit_in_the_store_is_used_and_a_missing_one_is_an_error() {
        let dir = folder("offline");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let home = dir.join("home");
        Kits::new(&home, false).update(&root).unwrap();
        let offline = Kits::new(&home, true);
        assert_eq!(offline.ensure(&root).unwrap().len(), 1);

        std::fs::remove_dir_all(home.join("kits")).unwrap();
        let missing = offline.ensure(&root).unwrap_err();
        assert!(missing.contains("isn't on this machine yet, and fetching is off"), "{missing}");
        // Online, it's fetched again, and it's the same kit.
        assert_eq!(Kits::new(&home, false).ensure(&root).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kit_fetched_with_other_files_than_kit_lock_pinned_is_refused() {
        let dir = folder("tampered");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let home = dir.join("home");
        let kits = Kits::new(&home, false);
        kits.update(&root).unwrap();
        let lock = std::fs::read_to_string(root.join("kit.lock")).unwrap();
        let pin = pins(&lock).unwrap().into_iter().next().unwrap();
        let other = fennec_blake3::hash(b"other files").to_hex();
        std::fs::write(root.join("kit.lock"), lock.replace(&pin.hash.to_hex(), &other)).unwrap();
        std::fs::remove_dir_all(home.join("kits")).unwrap();

        let refused = kits.ensure(&root).unwrap_err();
        assert!(refused.contains("isn't what kit.lock pinned"), "{refused}");
        let swapped = fennec_deps::Pin { hash: fennec_blake3::Hash::from_hex(&other).unwrap(), ..pin };
        assert!(!Kits::new(&home, false).stored(&swapped).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kit in the store is found only for a `kit.lock` line naming the address and commit it was
    /// fetched from (#2809). Before, an entry was named by its files' hash alone, so a line naming
    /// the reviewed repository with another kit's hash found that other kit, fetched once for any
    /// project on the machine, and loaded it under the reviewed one's name and grants.
    #[test]
    fn a_kit_in_the_store_is_found_only_for_the_address_it_was_fetched_from() {
        let dir = folder("swapped");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let other = dir.join("other");
        let other_commit = committed(
            &other,
            &[
                ("kit.toml", &kit_toml("physics", "")),
                ("src/lib.fen", "export def gravity() -> float:\n    return 1.6\n"),
            ],
        );
        let other_root = dir.join("elsewhere");
        write(
            &other_root.join("kit.toml"),
            &kit_toml("elsewhere", &from_git("physics", &other, &other_commit)),
        );
        write(&other_root.join("src/main.fen"), "def main():\n    pass\n");
        let home = dir.join("home");
        let kits = Kits::new(&home, false);
        kits.update(&root).unwrap();
        kits.update(&other_root).unwrap();
        let lock = std::fs::read_to_string(root.join("kit.lock")).unwrap();
        let pin = pins(&lock).unwrap().into_iter().next().unwrap();
        let theirs = pins(&std::fs::read_to_string(other_root.join("kit.lock")).unwrap()).unwrap();
        let theirs = theirs.first().unwrap();
        assert!(kits.stored(theirs).is_dir(), "the other kit is in the store");
        // One word of kit.lock changed: the other kit's hash, under the reviewed address.
        std::fs::write(root.join("kit.lock"), lock.replace(&pin.hash.to_hex(), &theirs.hash.to_hex()))
            .unwrap();

        let loading = kits.clone().for_loading().ensure(&root).unwrap_err();
        assert!(loading.contains("isn't on this machine yet: `fennec fetch` fetches every kit"), "{loading}");
        let fetched = kits.ensure(&root).unwrap_err();
        assert!(
            fetched.contains("isn't what kit.lock pinned")
                && fetched.contains("kit.lock's line, or the repository's history, may have been changed"),
            "{fetched}"
        );
        // `fennec update` pins what the reviewed address has, as it did.
        kits.update(&root).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("kit.lock")).unwrap(), lock);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Asking for one commit by its hash works where the host allows it; elsewhere its branches
    /// are fetched and the commit found among them. A commit that isn't there says so.
    #[test]
    fn a_commit_is_fetched_by_hash_or_found_among_branches() {
        let dir = folder("by-hash");
        let (repository, commit) = physics(&dir);
        git(&repository, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let kits = Kits::new(&dir.join("home"), false);
        assert!(kits.update(&root).is_ok());

        let missing = "0123456789abcdef0123456789abcdef01234567";
        write(&root.join("kit.toml"), &kit_toml("game", &from_git("physics", &repository, missing)));
        let said = kits.update(&root).unwrap_err();
        assert!(said.contains(&format!("has no commit {missing}")), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `git ls-remote` prints an annotated tag's own hash, which reaches the commit too. It's
    /// refused, naming the commit to write, since a tag can be deleted or made again.
    #[test]
    fn an_annotated_tags_hash_is_refused_naming_its_commit() {
        let dir = folder("tag-hash");
        let (repository, commit) = physics(&dir);
        git(&repository, &["tag", "--annotate", "--message", "the first", "v1.0"]);
        let tag = git(&repository, &["rev-parse", "v1.0"]);
        assert_ne!(tag, commit, "an annotated tag is an object of its own");
        let root = game(&dir, &from_git("physics", &repository, &tag));
        let kits = Kits::new(&dir.join("home"), false);

        let said = kits.update(&root).unwrap_err();
        assert!(said.contains(&format!("{tag} in file://")), "{said}");
        assert!(said.contains("is a tag's own hash, not its commit's"), "{said}");
        assert!(said.contains(&format!("write the commit it names, `commit = \"{commit}\"`")), "{said}");
        assert!(!root.join("kit.lock").exists(), "nothing is pinned: {said}");

        write(&root.join("kit.toml"), &kit_toml("game", &from_git("physics", &repository, &commit)));
        assert!(kits.update(&root).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_among_a_kits_files_is_refused() {
        let dir = folder("link");
        let (repository, _) = physics(&dir);
        std::os::unix::fs::symlink("/etc/passwd", repository.join("src/secret.fen")).unwrap();
        let commit = commit(&repository, &[]);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
        assert!(said.contains("has a link at src/secret.fen, and a kit's files can't be links"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kit whose files come to more than the store takes is refused from git's listing, before
    /// any of them is read: a dependency with a huge file can't take the machine's memory.
    #[test]
    fn a_dependency_too_big_is_refused_before_its_read() {
        let dir = folder("too-big");
        let (repository, _) = physics(&dir);
        let commit = commit(&repository, &[("src/huge.fen", &"# padding\n".repeat(1000))]);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).with_most_bytes(5000).update(&root).unwrap_err();
        assert!(
            said.contains("has more under `src` than a kit may, 5000 bytes, so none of it is read"),
            "{said}"
        );
        assert!(!dir.join("home/kits").exists(), "a kit too big was kept");
        // Within what it may come to, it's fetched.
        Kits::new(&dir.join("home"), false).update(&root).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two files whose names differ only by case, or whose folders do, are refused: git keeps both,
    /// but a Mac or Windows keeps one, and the same pin would build different code there.
    #[test]
    fn names_that_differ_only_by_case_are_refused() {
        for (one, other) in
            [("src/Shapes.fen", "src/shapes.fen"), ("src/Shapes/box.fen", "src/shapes/ball.fen")]
        {
            let dir = folder("case");
            let (repository, _) = physics(&dir);
            // Into git's index by hash, since a Mac's disk can't hold both.
            let blob = Command::new("git")
                .arg("-C")
                .arg(&repository)
                .args(["hash-object", "-w", "--stdin"])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let blob = String::from_utf8_lossy(&blob.stdout).trim().to_owned();
            for path in [one, other] {
                git(&repository, &["update-index", "--add", "--cacheinfo", &format!("100644,{blob},{path}")]);
            }
            git(&repository, &["commit", "--quiet", "-m", "both"]);
            let commit = git(&repository, &["rev-parse", "HEAD"]);
            let root = game(&dir, &from_git("physics", &repository, &commit));
            let said = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
            let (folded_one, folded_other) =
                if one.contains("/box") { ("src/Shapes", "src/shapes") } else { (one, other) };
            assert!(
                said.contains(&format!(
                    "has both {folded_one} and {folded_other}, which differ only by case"
                )),
                "{said}"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// A repository with these files beside the physics kit's, each the same few bytes, written
    /// into git's index by hash, since a Mac's disk can't hold two names it takes as one.
    fn physics_with(dir: &Path, paths: &[&str]) -> PathBuf {
        let (repository, _) = physics(dir);
        let blob = Command::new("git")
            .arg("-C")
            .arg(&repository)
            .args(["hash-object", "-w", "--stdin"])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let blob = String::from_utf8_lossy(&blob.stdout).trim().to_owned();
        // As a commit made on Linux has them: git on a Mac would write `e` and an accent as one.
        git(&repository, &["config", "core.precomposeUnicode", "false"]);
        for path in paths {
            git(&repository, &["update-index", "--add", "--cacheinfo", &format!("100644,{blob},{path}")]);
        }
        git(&repository, &["commit", "--quiet", "-m", "named"]);
        let commit = git(&repository, &["rev-parse", "HEAD"]);
        game(dir, &from_git("physics", &repository, &commit))
    }

    /// A module's file or folder named outside ASCII is refused, as Fennec's names are ASCII: a
    /// Mac may keep `café.fen` with its accent as one character or as `e` and the accent.
    #[test]
    fn a_module_named_outside_ascii_is_refused() {
        for path in ["src/caf\u{e9}.fen", "src/donn\u{e9}es/load.fen"] {
            let dir = folder("ascii");
            let root = physics_with(&dir, &[path]);
            let said = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
            assert!(said.contains(&format!("has a module at {path}")), "{said}");
            assert!(said.contains("a module's file and folders are named in ASCII"), "{said}");
            assert!(!dir.join("home/kits").exists(), "a module named outside ASCII was kept");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Data under `src`, as `embed_folder` takes, keeps its name as it is, in any language: it's
    /// pinned, kept, and loaded, each name read back byte for byte.
    #[test]
    fn a_data_file_keeps_its_name_outside_ascii() {
        let dir = folder("data-names");
        let names =
            ["src/donn\u{e9}es/\u{e9}t\u{e9}.json", "src/\u{6587}\u{5b57}.txt", "src/cafe\u{301}.txt"];
        let root = physics_with(&dir, &names);
        let kits = Kits::new(&dir.join("home"), false);
        let said = kits.update(&root).unwrap();
        assert!(said.ends_with(", 5 files\n"), "{said}");
        let found = kits.for_loading().ensure(&root).unwrap();
        let folder = &found.first().unwrap().folder;
        for name in names {
            assert!(folder.join(name).is_file(), "{name} wasn't kept as it is");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two data files whose names differ only in how an accent is written, as one character or
    /// as `e` and the accent: a Mac keeps them as one file, so there the kit would never load as
    /// pinned, and it's refused when it's fetched, naming them. Where they're two files, as on
    /// Linux, they're kept.
    #[test]
    fn data_files_this_machine_keeps_as_one_are_refused_when_fetched() {
        let composed = "src/caf\u{e9}.txt";
        let decomposed = "src/cafe\u{301}.txt";
        let dir = folder("data-pair");
        let root = physics_with(&dir, &[composed, decomposed]);
        let kits = Kits::new(&dir.join("home"), false);
        let kept = kits.update(&root);
        if cfg!(target_os = "macos") {
            let said = kept.unwrap_err();
            assert!(said.contains("this machine doesn't keep the kit's file names as they are"), "{said}");
            assert!(said.contains(composed) || said.contains(decomposed), "{said}");
            let left: Vec<_> = std::fs::read_dir(dir.join("home/kits"))
                .map_or_else(|_| Vec::new(), |items| items.flatten().collect());
            assert!(left.is_empty(), "a kit this machine can't keep was left in the store");
        } else {
            kept.unwrap();
            kits.for_loading().ensure(&root).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Bytes no one can squeeze, for a file beside `src` that git can't pack small.
    fn unpackable(bytes: usize) -> Vec<u8> {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        (0..bytes)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    /// The physics kit with 3 MiB beside `src`, three times what the store is let take here.
    fn physics_with_assets(dir: &Path) -> (PathBuf, String) {
        let (repository, _) = physics(dir);
        std::fs::write(repository.join("assets.bin"), unpackable(3 << 20)).unwrap();
        let commit = commit(&repository, &[]);
        (repository, commit)
    }

    /// From a host that lets a fetch take only some of a commit, as GitHub does, a kit's fetch
    /// takes `kit.toml` and `src` and none of what's beside them.
    #[test]
    fn a_fetch_takes_only_kit_toml_and_src_from_a_host_that_allows_it() {
        let dir = folder("filtered");
        let (repository, commit) = physics_with_assets(&dir);
        git(&repository, &["config", "uploadpack.allowFilter", "true"]);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).with_most_bytes(1 << 20).update(&root).unwrap();
        assert!(said.ends_with(", 2 files\n"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// From a host that sends the whole commit, a fetch is stopped once it has taken more than a
    /// kit may, and leaves nothing behind.
    #[test]
    fn a_fetch_from_a_host_that_sends_everything_is_stopped_at_what_a_kit_may_take() {
        let dir = folder("unfiltered");
        let (repository, commit) = physics_with_assets(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).with_most_bytes(1 << 20).update(&root).unwrap_err();
        assert!(
            said.contains("sent more than a kit may take, 1048576 bytes, before its files could be counted"),
            "{said}"
        );
        assert!(!dir.join("home/kits").exists(), "a kit too big was kept");
        let left: Vec<_> =
            std::fs::read_dir(dir.join("home/work")).unwrap().flatten().map(|entry| entry.path()).collect();
        assert!(left.is_empty(), "the fetch left {left:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A host that takes the connection and never answers is given up on once nothing has come
    /// for the store's stall, here a second, rather than holding `fennec update` forever.
    #[test]
    fn a_host_that_never_answers_is_given_up_on() {
        let dir = folder("silent");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/studio/physics.git", listener.local_addr().unwrap());
        let commit = "ab".repeat(20);
        let root = game(&dir, &format!("physics = {{ git = \"{url}\", commit = \"{commit}\" }}\n"));
        let started = std::time::Instant::now();
        let said = Kits::new(&dir.join("home"), false)
            .with_stall(std::time::Duration::from_secs(1))
            .update(&root)
            .unwrap_err();
        assert!(said.contains(&format!("{url} sent nothing for 1 s, so the fetch was stopped")), "{said}");
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
        drop(listener);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A fetch that was stopped, by Ctrl-C or a kill, leaves its scratch folder in
    /// `~/.fennec/work`. The next fetch takes away each one that the fetch holding it no longer
    /// holds, and leaves one that's still going.
    #[test]
    fn what_a_stopped_fetch_left_is_taken_away_by_the_next() {
        let dir = folder("left");
        let (repository, commit) = physics(&dir);
        let root = game(&dir, &from_git("physics", &repository, &commit));
        let work = dir.join("home/work");
        for left in ["fetch-1-0", "fetch-1-1"] {
            write(&work.join(left).join("repository/objects/pack/tmp_pack"), "half a fetch");
            write(&work.join(format!("{left}.held")), "");
        }
        let going = std::fs::File::open(work.join("fetch-1-1.held")).unwrap();
        going.lock().unwrap();
        Kits::new(&dir.join("home"), false).update(&root).unwrap();
        assert!(!work.join("fetch-1-0").exists() && !work.join("fetch-1-0.held").exists());
        assert!(
            work.join("fetch-1-1/repository/objects/pack/tmp_pack").is_file(),
            "a fetch still going lost its folder"
        );
        drop(going);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kit_inside_a_repository_is_found_by_its_folder() {
        let dir = folder("folder");
        let repository = dir.join("fennec");
        let commit = committed(
            &repository,
            &[
                ("kits/postgres/kit.toml", &kit_toml("postgres", "")),
                ("kits/postgres/src/lib.fen", "export def port() -> int:\n    return 5432\n"),
                ("kit.toml", "not this one\n"),
            ],
        );
        let line = format!(
            "postgres = {{ git = \"{}\", commit = \"{commit}\", folder = \"kits/postgres\" }}\n",
            file_url(&repository)
        );
        let root = game(&dir, &line);
        let kits = Kits::new(&dir.join("home"), false);
        let said = kits.update(&root).unwrap();
        assert!(said.contains(" kits/postgres at "), "{said}");
        let found = kits.ensure(&root).unwrap();
        let folder = &found.first().unwrap().folder;
        assert!(std::fs::read_to_string(folder.join("kit.toml")).unwrap().contains("name = \"postgres\""));
        assert!(folder.join("src/lib.fen").is_file());

        let elsewhere = line.replace("kits/postgres", "kits/mysql");
        write(&root.join("kit.toml"), &kit_toml("game", &elsewhere));
        let said = kits.update(&root).unwrap_err();
        assert!(said.contains("has no kit.toml in `kits/mysql`"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kit's dependencies' dependencies are pinned in its kit.lock too, and a kit from a path
    /// isn't pinned at all. Two different kits under one name are an error, which names the kit
    /// that names each.
    #[test]
    fn dependencies_of_dependencies_are_pinned_and_a_name_means_one_kit() {
        let dir = folder("deeper");
        let (physics, first) = physics(&dir);
        let shapes = dir.join("shapes");
        let shapes_commit = committed(
            &shapes,
            &[("kit.toml", &kit_toml("shapes", &from_git("physics", &physics, &first))), ("src/lib.fen", "")],
        );
        let tools = dir.join("tools");
        write(&tools.join("kit.toml"), &kit_toml("tools", &from_git("physics", &physics, &first)));
        let root = game(
            &dir,
            &format!("{}tools = {{ path = \"../tools\" }}\n", from_git("shapes", &shapes, &shapes_commit)),
        );
        // `shapes`, from git, names `physics` by `file://`, which only these tests may allow: they
        // can't serve a repository over https or ssh. Without it, that's refused.
        let refused = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
        assert!(refused.contains("`shapes` is from git, and names `physics` at `file://"), "{refused}");
        let kits = Kits::new(&dir.join("home"), false).with_local_git_chains();
        kits.update(&root).unwrap();
        let pinned = pins(&std::fs::read_to_string(root.join("kit.lock")).unwrap()).unwrap();
        let names: Vec<&str> = pinned.iter().map(|pin| pin.name.as_str()).collect();
        assert_eq!(names, ["shapes", "physics"]);
        let found = kits.ensure(&root).unwrap();
        let tools_found = found.iter().find(|found| found.name == "tools").unwrap();
        assert_eq!((tools_found.folder.clone(), tools_found.pin.clone()), (tools.clone(), None));

        let second = commit(&physics, &[("src/lib.fen", "")]);
        write(&tools.join("kit.toml"), &kit_toml("tools", &from_git("physics", &physics, &second)));
        let said = kits.update(&root).unwrap_err();
        assert!(said.contains("two kits are named `physics`: `shapes` names one from "), "{said}");
        assert!(said.contains(", and `tools` names one from "), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kit fetched from git naming another by an address no dependency may have, like `ext::`,
    /// is refused, saying which kit and which address.
    #[test]
    fn a_kit_from_git_naming_an_unknown_address_is_refused() {
        let dir = folder("git-ext");
        let repository = dir.join("engine");
        let commit = committed(
            &repository,
            &[(
                "kit.toml",
                &kit_toml(
                    "engine",
                    "tools = { git = \"ext::sh -c touch% pwned\", commit = \"0000000000000000000000000000000000000000\" }\n",
                ),
            )],
        );
        let root = game(&dir, &from_git("engine", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
        assert!(said.contains("`engine`, which this kit names"), "{said}");
        assert!(said.contains("`ext::sh -c touch% pwned` isn't a git repository's address"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kit_from_git_cant_name_a_path() {
        let dir = folder("git-path");
        let repository = dir.join("engine");
        let commit =
            committed(&repository, &[("kit.toml", &kit_toml("engine", "tools = { path = \"../tools\" }\n"))]);
        let root = game(&dir, &from_git("engine", &repository, &commit));
        let said = Kits::new(&dir.join("home"), false).update(&root).unwrap_err();
        assert!(
            said.contains("`tools` comes from the path `../tools`, and `engine` that names it is from git"),
            "{said}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
