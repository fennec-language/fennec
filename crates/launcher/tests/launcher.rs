//! What the launcher installs and runs. Each test makes a release in a folder, as CI would, with
//! a toolchain whose `fennec` is a script saying what it was asked, and signs it with keys made
//! for the test.

#[cfg(test)]
#[cfg(unix)]
#[path = "common/signing.rs"]
mod signing;

// The helpers unwrap and index as freely as the tests themselves.
#[cfg(test)]
#[cfg(unix)]
mod launcher {
    use std::path::{Path, PathBuf};

    use fennec_dist::newest::{Day, Newest};
    use fennec_dist::{Kind, Manifest, PublicKey};
    use fennec_launcher::{Launcher, PROGRAMS};
    use ring::signature::Ed25519KeyPair;

    const TARGET: &str = "aarch64-apple-darwin";

    /// A folder of its own for a test, empty.
    fn scratch(name: &str) -> Scratch {
        // Linux won't start a file while anything holds it open to write, and a process another
        // test thread starts holds a copy of every open file until it runs its program. So a test
        // that writes a toolchain and starts it could find it busy: there, these tests take
        // turns. macOS has no such rule, and checks each new program the first time it starts,
        // one at a time, so taking turns there would only make them slow.
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn =
            cfg!(target_os = "linux").then(|| TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let dir = std::env::temp_dir().join(format!("fennec-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch { dir: fennec_temp::Temp::at(std::fs::canonicalize(dir).unwrap()), _turn: turn }
    }

    /// A test's folder, held with its turn.
    struct Scratch {
        dir: fennec_temp::Temp,
        _turn: Option<std::sync::MutexGuard<'static, ()>>,
    }

    impl std::ops::Deref for Scratch {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.dir
        }
    }

    impl AsRef<Path> for Scratch {
        fn as_ref(&self) -> &Path {
            &self.dir
        }
    }

    use super::signing::sign;

    /// A day far off, for a `newest` that doesn't expire in a test.
    const GOOD: &str = "2999-01-01";

    /// Writes `newest` into `folder`, numbered `number`, naming `toolchain` and `launcher` the
    /// newest, withdrawing `withdrawn`, good until `expires`, signed in its namespace by each of
    /// `signers`, one signature after another.
    fn newest_in(
        folder: &Path,
        number: u64,
        (toolchain, launcher): (&str, &str),
        withdrawn: &[&str],
        expires: &str,
        signers: &[&Ed25519KeyPair],
    ) {
        let newest = Newest {
            number,
            expires: Day::parse(expires).unwrap(),
            toolchain: toolchain.to_owned(),
            launcher: launcher.to_owned(),
            withdrawn: withdrawn.iter().map(|version| (*version).to_owned()).collect(),
            revoked: Vec::new(),
        };
        newest_written(folder, &newest, signers);
    }

    /// Writes `newest` into `folder`, signed in its namespace by each of `signers`.
    fn newest_written(folder: &Path, newest: &Newest, signers: &[&Ed25519KeyPair]) {
        let text = newest.write();
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("newest"), &text).unwrap();
        let signatures: String =
            signers.iter().map(|pair| sign(pair, "fennec-newest", text.as_bytes())).collect();
        std::fs::write(folder.join("newest.sig"), signatures).unwrap();
    }

    /// A number for each `newest` a test writes, each higher than the last.
    fn next_number() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    /// A key made for a test, and its public key as the launcher trusts one.
    fn key() -> (Ed25519KeyPair, PublicKey) {
        super::signing::made_key().unwrap()
    }

    /// The other release key each test's toolchains are signed by and its launchers trust, beside
    /// the test's own: a toolchain needs two of the keys.
    fn other_key() -> &'static (Ed25519KeyPair, PublicKey) {
        static OTHER: std::sync::OnceLock<(Ed25519KeyPair, PublicKey)> = std::sync::OnceLock::new();
        OTHER.get_or_init(key)
    }

    /// A tar's header for an entry.
    fn header(name: &str, size: usize, mode: u32, kind: u8) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
        header[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        header
    }

    /// A `.tar.gz` of entries: a path, a mode and bytes, or a kind of entry with no bytes.
    fn tar_gz(entries: &[(&str, u32, &[u8], u8)]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, mode, bytes, kind) in entries {
            tar.extend(header(name, bytes.len(), *mode, *kind));
            tar.extend_from_slice(bytes);
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.resize(tar.len() + 1024, 0);
        let mut gzip = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        gzip.extend(miniz_oxide::deflate::compress_to_vec(&tar, 6));
        gzip.extend_from_slice(&[0; 8]);
        gzip
    }

    /// The `fennec` of a test's toolchain: a script that says its version and what it was asked.
    fn script(version: &str) -> Vec<u8> {
        format!("#!/bin/sh\necho \"fennec {version}: $*\"\nexit 3\n").into_bytes()
    }

    /// A release of `version` in `dist`, of the archive given, signed by `pair` and `other_key`.
    fn release_of(dist: &Path, version: &str, archive: &[u8], pair: &Ed25519KeyPair) {
        release_as(dist, version, archive, "tar.gz", pair);
    }

    /// Like `release_of`, with an archive of the kind `extension` names.
    fn release_as(dist: &Path, version: &str, archive: &[u8], extension: &str, pair: &Ed25519KeyPair) {
        let folder = dist.join(format!("v{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        let file = format!("fennec-v{version}-{TARGET}.{extension}");
        std::fs::write(folder.join(&file), archive).unwrap();
        let manifest =
            Manifest::of_archives(Kind::Toolchain, version, &[(file, archive.to_vec())]).unwrap().write();
        let name = format!("fennec-v{version}.manifest");
        std::fs::write(folder.join(&name), &manifest).unwrap();
        std::fs::write(
            folder.join(format!("{name}.sig")),
            sign(pair, "fennec-toolchain", manifest.as_bytes())
                + &sign(&other_key().0, "fennec-toolchain", manifest.as_bytes()),
        )
        .unwrap();
    }

    /// A release of `version` whose toolchain is a script, signed by `pair`.
    fn release(dist: &Path, version: &str, pair: &Ed25519KeyPair) {
        let top = format!("fennec-v{version}-{TARGET}");
        let archive = tar_gz(&[
            (&format!("{top}/"), 0o755, b"", b'5'),
            (&format!("{top}/fennec"), 0o755, &script(version), b'0'),
            (&format!("{top}/licenses/notice.txt"), 0o644, b"notice", b'0'),
        ]);
        release_of(dist, version, &archive, pair);
    }

    fn launcher(dir: &Path, trusted: &PublicKey) -> Launcher {
        Launcher {
            home: dir.join("home"),
            dist: dir.join("dist").display().to_string(),
            offline: false,
            trusted: vec![trusted.clone(), other_key().1.clone()],
            target: TARGET.to_owned(),
            web: Box::new(fennec_launcher::Helper(PathBuf::from(env!("CARGO_BIN_EXE_fennec-fetch")))),
        }
    }

    fn kit(dir: &Path, version: &str) -> PathBuf {
        let kit = dir.join("game");
        std::fs::create_dir_all(kit.join("src")).unwrap();
        std::fs::write(
            kit.join("kit.toml"),
            format!("name = \"game\"\nversion = \"0.1.0\"\nfennec = \"{version}\"\n"),
        )
        .unwrap();
        kit
    }

    fn ran(command: &Path, arg: &str) -> (String, Option<i32>) {
        let output = std::process::Command::new(command).arg(arg).output().unwrap();
        (String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code())
    }

    #[test]
    fn a_kit_gets_its_toolchain_once_pins_it_and_runs_it_from_then_on() {
        let dir = scratch("first");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let launcher = launcher(&dir, &public);
        let command = launcher.toolchain_for(&kit.join("src")).unwrap();
        assert_eq!(ran(&command, "run"), ("fennec 0.4.2: run\n".to_owned(), Some(3)));
        let lock = std::fs::read_to_string(kit.join("kit.lock")).unwrap();
        let manifest = std::fs::read(dir.join("dist/v0.4.2/fennec-v0.4.2.manifest")).unwrap();
        assert!(
            lock.ends_with(&format!("toolchain 0.4.2 {}\n", fennec_blake3::hash(&manifest).to_hex())),
            "{lock}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("home/toolchains/0.4.2/licenses/notice.txt")).unwrap(),
            "notice"
        );
        // Nothing is fetched again: the release can be gone, and the launcher can be offline.
        std::fs::remove_dir_all(dir.join("dist")).unwrap();
        let offline = Launcher { offline: true, ..launcher };
        assert_eq!(offline.toolchain_for(&kit).unwrap(), command);
        assert_eq!(offline.installed(), ["0.4.2"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn offline_nothing_is_fetched() {
        let dir = scratch("offline");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let offline = Launcher { offline: true, ..launcher(&dir, &public) };
        assert_eq!(
            offline.toolchain_for(&kit).unwrap_err(),
            "Fennec 0.4.2 isn't installed, and --offline says not to fetch it"
        );
        assert!(offline.installed().is_empty() && !kit.join("kit.lock").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_release_no_trusted_key_signed_is_never_installed() {
        let dir = scratch("untrusted");
        let ((pair, _), (_, trusted)) = (key(), key());
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let launcher = launcher(&dir, &trusted);
        // Signed by a key it doesn't trust and the one other it does: one of two isn't enough.
        let refused = launcher.toolchain_for(&kit).unwrap_err();
        assert!(refused.contains("signed by 1 of the 2 keys") && refused.contains("it needs 2"), "{refused}");
        assert!(launcher.installed().is_empty() && !kit.join("kit.lock").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_archive_changed_after_its_release_was_signed_is_never_installed() {
        let dir = scratch("changed");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let archive = dir.join(format!("dist/v0.4.2/fennec-v0.4.2-{TARGET}.tar.gz"));
        let mut bytes = std::fs::read(&archive).unwrap();
        let last = bytes.len() - 9;
        bytes[last] ^= 1;
        std::fs::write(&archive, bytes).unwrap();
        let launcher = launcher(&dir, &public);
        assert!(launcher.toolchain_for(&kit(&dir, "0.4.2")).unwrap_err().contains("has the hash"));
        assert_eq!(launcher.installed(), Vec::<String>::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_kit_runs_only_the_toolchain_its_lock_pins() {
        let dir = scratch("pinned");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let mine = launcher(&dir, &public);
        mine.toolchain_for(&kit).unwrap();
        // The same version released again, as another build: a teammate's machine fetching it
        // now gets a manifest the kit's lock doesn't pin, and refuses it.
        let elsewhere = Launcher { home: dir.join("teammate"), ..launcher(&dir, &public) };
        let top = format!("fennec-v0.4.2-{TARGET}");
        let other = tar_gz(&[(&format!("{top}/fennec"), 0o755, &script("0.4.2-other"), b'0')]);
        std::fs::remove_dir_all(dir.join("dist")).unwrap();
        release_of(&dir.join("dist"), "0.4.2", &other, &pair);
        assert!(elsewhere.toolchain_for(&kit).unwrap_err().contains("isn't the one kit.lock pins"));
        assert_eq!(elsewhere.installed(), Vec::<String>::new());
        // And one installed some other way isn't run either.
        let manifest = mine.home.join("toolchains/0.4.2/manifest");
        std::fs::write(&manifest, "fennec toolchain 0.4.2\n").unwrap();
        assert!(mine.toolchain_for(&kit).unwrap_err().contains("installed isn't the one kit.lock pins"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_fennec_update_moves_a_pin() {
        let dir = scratch("moved");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        release(&dir.join("dist"), "0.4.3", &pair);
        let kit = kit(&dir, "0.4.2");
        let launcher = launcher(&dir, &public);
        launcher.toolchain_for(&kit).unwrap();
        std::fs::write(kit.join("kit.toml"), "name = \"game\"\nversion = \"0.1.0\"\nfennec = \"0.4.3\"\n")
            .unwrap();
        assert_eq!(
            launcher.toolchain_for(&kit).unwrap_err(),
            "kit.toml asks for Fennec 0.4.3, and kit.lock pins 0.4.2: `fennec update` moves the pin"
        );
        assert_eq!(launcher.installed(), ["0.4.2"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A kit in group-writable folders, as a umask of 002 makes them, runs the toolchain it pins.
    /// One in a folder anyone can write to stops, saying the `chmod` that fixes it: it never runs
    /// the default toolchain in place of the one the kit asks for.
    #[test]
    #[cfg(unix)]
    fn a_kit_toml_not_trusted_stops_and_never_runs_the_default() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("trust");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        release(&dir.join("dist"), "0.4.3", &pair);
        let launcher = launcher(&dir, &public);
        launcher.set_default("0.4.3").unwrap();
        let kit = kit(&dir, "0.4.2");
        let mode = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(&kit, 0o775);
        mode(&kit.join("src"), 0o775);
        mode(&kit.join("kit.toml"), 0o664);
        assert_eq!(ran(&launcher.toolchain_for(&kit.join("src")).unwrap(), "x").0, "fennec 0.4.2: x\n");
        mode(&kit, 0o777);
        let refused = launcher.toolchain_for(&kit.join("src")).unwrap_err();
        let shown = std::fs::canonicalize(&kit).unwrap();
        assert!(
            refused.contains(&format!("can be written by anyone: `chmod o-w {}` fixes it", shown.display())),
            "{refused}"
        );
        assert!(launcher.update(&kit, false).unwrap_err().contains("chmod o-w"));
        mode(&kit, 0o755);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn outside_a_kit_the_default_toolchain_runs() {
        let dir = scratch("default");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let launcher = launcher(&dir, &public);
        // Nothing installed, and nothing fetched to find one.
        let none = launcher.toolchain_for(&dir).unwrap_err();
        assert!(none.contains("`fennec toolchain install --latest` installs the newest"), "{none}");
        let offline = Launcher { offline: true, ..self::launcher(&dir, &public) };
        assert!(offline.set_default("0.4.2").unwrap_err().contains("isn't installed"));
        // Setting one fetches it if it has to.
        launcher.set_default("0.4.2").unwrap();
        assert_eq!(launcher.default_version().as_deref(), Some("0.4.2"));
        assert_eq!(ran(&launcher.toolchain_for(&dir).unwrap(), "x").0, "fennec 0.4.2: x\n");
        launcher.remove("0.4.2").unwrap();
        assert_eq!(launcher.installed(), Vec::<String>::new());
        assert!(launcher.remove("0.4.2").is_err() && launcher.remove("../home").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_archive_reaching_outside_its_folder_is_never_unpacked() {
        let dir = scratch("outside");
        let (pair, public) = key();
        let top = format!("fennec-v0.4.2-{TARGET}");
        let fennec = (format!("{top}/fennec"), 0o755, script("0.4.2"), b'0');
        for (name, kind) in
            [(format!("{top}/../evil"), b'0'), ("evil".to_owned(), b'0'), (format!("{top}/link"), b'2')]
        {
            let archive =
                tar_gz(&[(&fennec.0, fennec.1, &fennec.2, fennec.3), (&name, 0o644, b"evil", kind)]);
            let _ = std::fs::remove_dir_all(dir.join("dist"));
            release_of(&dir.join("dist"), "0.4.2", &archive, &pair);
            let launcher = launcher(&dir, &public);
            let refused = launcher.ensure("0.4.2", None).unwrap_err();
            assert!(
                refused.contains("isn't in its folder") || refused.contains("is a link"),
                "{name}: {refused}"
            );
            assert!(
                launcher.installed().is_empty()
                    && !dir.join("evil").exists()
                    && !dir.join("home/toolchains/evil").exists()
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_installed_launcher_trusts_only_the_keys_built_in_and_hands_off_as_it_is() {
        let dir = scratch("command");
        let (pair, _) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let fennec = |args: &[&str]| {
            std::process::Command::new(env!("CARGO_BIN_EXE_fennec-launcher"))
                .args(args)
                .current_dir(&kit)
                .env("FENNEC_HOME", dir.join("home"))
                .env("FENNEC_DIST", dir.join("dist"))
                .env_remove("FENNEC_OFFLINE")
                .output()
                .unwrap()
        };
        let refused = fennec(&["run"]);
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success() && said.contains("signed by 0 of the 0 keys"), "{said}");
        // One installed and pinned another way, here by a launcher trusting a test's key, is run,
        // with the arguments and exit code as they are. Only a leading `--offline` is the launcher's.
        let (signer, trusted) = key();
        release(&dir.join("other"), "0.4.2", &signer);
        let by_hand = Launcher { dist: dir.join("other").display().to_string(), ..launcher(&dir, &trusted) };
        by_hand.toolchain_for(&kit).unwrap();
        let ran = fennec(&["--offline", "run", "--offline", "main.fen"]);
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "fennec 0.4.2: run --offline main.fen\n");
        assert_eq!(ran.status.code(), Some(3));
        let listed = fennec(&["toolchain", "list"]);
        assert_eq!(String::from_utf8_lossy(&listed.stdout), "0.4.2 (for scripts, this kit)\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A toolchain as if installed, whose `fennec` says what it was asked.
    fn installed(home: &Path, version: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = home.join("toolchains").join(version);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("manifest"), format!("fennec toolchain {version}\n")).unwrap();
        std::fs::write(folder.join("fennec"), script(version)).unwrap();
        std::fs::set_permissions(folder.join("fennec"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The launcher's output and exit code, run in `at` with `home` as Fennec's folder.
    fn run_in(at: &Path, home: &Path, args: &[&str]) -> (String, String, Option<i32>) {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_fennec-launcher"))
            .args(args)
            .current_dir(at)
            .env("FENNEC_HOME", home)
            .env("FENNEC_DIST", home.join("no releases here"))
            .env_remove("FENNEC_OFFLINE")
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.code(),
        )
    }

    /// A toolchain 0.4.2 installed in a Fennec folder of its own, whose folder says it speaks this
    /// daemon protocol, with a stand-in for its build daemon listening where the toolchain's would.
    struct StandIn {
        dir: Scratch,
        home: fennec_temp::Temp,
        /// The toolchain's `daemon-protocol` file.
        says: PathBuf,
        socket: PathBuf,
        daemon: std::os::unix::net::UnixListener,
        /// The launcher's whole environment, which names the daemon's socket as the toolchain's would.
        environment: [(String, String); 2],
    }

    const STAND_IN: fennec_daemon::Build<'static> =
        fennec_daemon::Build { version: "0.4.2", build: "00112233445566778899aabbccddeeff" };

    impl StandIn {
        fn new(name: &str) -> StandIn {
            use std::os::unix::fs::DirBuilderExt as _;
            let dir = scratch(name);
            // Short, so the daemon's socket fits in Fennec's folder.
            let home = PathBuf::from(format!("/tmp/fennec-launcher-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(&home).unwrap();
            let home = fennec_temp::Temp::at(home);
            installed(&home, "0.4.2");
            let says = home.join("toolchains/0.4.2").join(fennec_daemon::PROTOCOL_FILE);
            std::fs::write(&says, STAND_IN.protocol_line()).unwrap();
            let environment = [
                ("PATH".to_owned(), std::env::var("PATH").unwrap()),
                ("FENNEC_HOME".to_owned(), home.to_str().unwrap().to_owned()),
            ];
            let hash = fennec_daemon::environment_of(
                environment.iter().map(|(name, value)| (name.into(), value.into())),
            );
            std::fs::DirBuilder::new().mode(0o700).create(home.join("daemon")).unwrap();
            let socket = home.join("daemon").join(format!("{}{hash}.sock", STAND_IN.socket_start()));
            let daemon = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            StandIn { dir, home, says, socket, daemon, environment }
        }

        /// The launcher, started with `args` and only the environment, and `also`.
        fn launcher(&self, args: &[&str], also: &[(&str, &str)]) -> std::process::Child {
            std::process::Command::new(env!("CARGO_BIN_EXE_fennec-launcher"))
                .args(args)
                .current_dir(&*self.dir)
                .env_clear()
                .envs(self.environment.clone())
                .envs(also.iter().copied())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        }

        /// Reads one request `launcher` sends, makes its program unless `outcome` stops it short, and
        /// answers: what it was asked, one line each.
        fn serve(&self, launcher: &mut std::process::Child, outcome: &fennec_daemon::Outcome) -> Vec<String> {
            use std::io::{BufRead as _, Write as _};
            use std::os::unix::fs::PermissionsExt as _;
            let stream = self.asked_by(launcher);
            let mut lines = Vec::new();
            let mut reader = std::io::BufReader::new(&stream);
            while lines.last().is_none_or(|line| line != "end") {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0, "{lines:?}");
                lines.push(line.trim_end_matches('\n').to_owned());
            }
            if outcome.code == 0 {
                let program = Path::new(&lines[4]);
                std::fs::write(program, "#!/bin/sh\necho \"program $0: $*\"\nexit 5\n").unwrap();
                std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            (&stream).write_all(outcome.encode().as_bytes()).unwrap();
            lines
        }

        /// The connection `launcher` makes to the daemon. A launcher that ends without one, or hasn't
        /// made one within a minute, fails the test with what it said. Waiting with no end hung the
        /// test, and every Coverage run from 2026-11-25 was cancelled at its limit, saying nothing.
        fn asked_by(&self, launcher: &mut std::process::Child) -> std::os::unix::net::UnixStream {
            let deadline = std::time::Instant::now() + std::time::Duration::from_mins(1);
            self.daemon.set_nonblocking(true).unwrap();
            loop {
                match self.daemon.accept() {
                    Ok((stream, _)) => {
                        self.daemon.set_nonblocking(false).unwrap();
                        // On macOS a connection takes its listener's mode.
                        stream.set_nonblocking(false).unwrap();
                        return stream;
                    }
                    Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock, "{err}"),
                }
                let ended = launcher.try_wait().unwrap();
                if ended.is_none() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                let how = ended.map_or_else(
                    || {
                        launcher.kill().unwrap();
                        "within a minute".to_owned()
                    },
                    |status| format!("and ended with {status}"),
                );
                let (printed, said) = (read_all(launcher.stdout.take()), read_all(launcher.stderr.take()));
                panic!("the launcher didn't ask the daemon {how}\n--- printed\n{printed}--- said\n{said}");
            }
        }
    }

    /// All that's left to read from a launcher's output.
    fn read_all(output: Option<impl std::io::Read>) -> String {
        let mut all = String::new();
        if let Some(mut output) = output {
            std::io::Read::read_to_string(&mut output, &mut all).unwrap();
        }
        all
    }

    /// What a launcher printed, and its exit code.
    fn ended(child: std::process::Child) -> (String, String, Option<i32>) {
        let output = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            output.status.code(),
        )
    }

    /// A plain `fennec run`, with the toolchain's build daemon up, is asked of the daemon by the
    /// launcher, with the request the toolchain would send, and the launcher then becomes the
    /// program the daemon made, with its arguments. A run the daemon stops short ends as it says.
    #[test]
    fn a_plain_run_asks_the_toolchains_daemon_and_becomes_the_program() {
        let stand_in = StandIn::new("daemon");
        let mut child = stand_in.launcher(&["+0.4.2", "run", "main.fen", "a", "-b"], &[]);
        let asked = stand_in
            .serve(&mut child, &fennec_daemon::Outcome { stdout: "checked\n".into(), ..Default::default() });
        // A script's `$0` is its own file, whatever it was called: what it's called is held where
        // the toolchain does the same, by the CLI tests of `fennec run`.
        let program = &asked[4];
        assert_eq!(ended(child), (format!("checked\nprogram {program}: a -b\n"), String::new(), Some(5)));
        let named = program.strip_prefix(&format!("{}/fennec-run-", stand_in.home.join("work").display()));
        assert!(named.is_some_and(|rest| rest.split('-').count() == 3), "{program}");
        let expected = [
            "fennec 0.4.2 00112233445566778899aabbccddeeff",
            "run",
            stand_in.dir.to_str().unwrap(),
            "main.fen",
            program,
            "tested",
            "two streams",
            "end",
        ];
        assert_eq!(asked, expected);

        // `run` alone is the folder's program, as the toolchain's is.
        let mut child = stand_in.launcher(&["+0.4.2", "run"], &[]);
        let asked = stand_in.serve(&mut child, &fennec_daemon::Outcome::default());
        assert_eq!(ended(child), (format!("program {}: \n", asked[4]), String::new(), Some(5)));
        assert_eq!(asked[3], ".");

        let mut child = stand_in.launcher(&["+0.4.2", "run", "main.fen"], &[]);
        let asked =
            stand_in.serve(&mut child, &fennec_daemon::Outcome::failure("error: a test failed\n".into()));
        assert_eq!(ended(child), (String::new(), "error: a test failed\n".to_owned(), Some(1)));
        assert!(!Path::new(&asked[4]).exists());
    }

    /// Anything but a plain `fennec run` the launcher can ask a daemon of goes to the toolchain,
    /// whose `fennec` says so, and the daemon is never asked: `--cpu`, `--offline`, another
    /// command, `CI`, `FENNEC_NO_DAEMON`, `FENNEC_RUN_WAITS`, a release that doesn't say it speaks
    /// this protocol, as its version, or no daemon.
    #[test]
    fn anything_else_goes_to_the_toolchain_and_the_daemon_is_never_asked() {
        let stand_in = StandIn::new("handed");
        stand_in.daemon.set_nonblocking(true).unwrap();
        let handed = |args: &[&str], also: &[(&str, &str)], said: &str| {
            let (stdout, _, code) = ended(stand_in.launcher(args, also));
            assert_eq!((stdout.as_str(), code), (said, Some(3)), "{args:?} {also:?}");
            let asked = stand_in.daemon.accept();
            assert!(
                asked.as_ref().is_err_and(|err| err.kind() == std::io::ErrorKind::WouldBlock),
                "{asked:?}"
            );
        };
        let plain = ["+0.4.2", "run", "main.fen"];
        let toolchain = "fennec 0.4.2: run main.fen\n";
        handed(
            &["+0.4.2", "run", "--cpu", "baseline", "x.fen"],
            &[],
            "fennec 0.4.2: run --cpu baseline x.fen\n",
        );
        handed(
            &["+0.4.2", "run", "x.fen", "--cpu", "baseline"],
            &[],
            "fennec 0.4.2: run x.fen --cpu baseline\n",
        );
        handed(&["+0.4.2", "run", "--no-test"], &[], "fennec 0.4.2: run --no-test\n");
        handed(&["+0.4.2", "build"], &[], "fennec 0.4.2: build\n");
        handed(&["--offline", "+0.4.2", "run", "main.fen"], &[], toolchain);
        for heeded in ["CI", "FENNEC_NO_DAEMON", "FENNEC_RUN_WAITS", "FENNEC_OFFLINE"] {
            handed(&plain, &[(heeded, "1")], toolchain);
        }
        let other_build = "00112233445566778899aabbccddeeff\n";
        for other in [format!("2 0.4.2 {other_build}"), format!("1 0.4.3 {other_build}"), String::new()] {
            std::fs::write(&stand_in.says, other).unwrap();
            handed(&plain, &[], toolchain);
        }
        std::fs::write(&stand_in.says, STAND_IN.protocol_line()).unwrap();
        // With no daemon to ask, it goes to the toolchain, which starts one.
        std::fs::remove_file(&stand_in.socket).unwrap();
        let (stdout, _, code) = ended(stand_in.launcher(&plain, &[]));
        assert_eq!((stdout.as_str(), code), (toolchain, Some(3)));
    }

    /// `+0.4.2` runs that version anywhere, and leaves what a kit pins alone.
    #[test]
    fn a_plus_runs_that_version_this_once_and_changes_no_pin() {
        let dir = scratch("plus");
        let home = dir.join("home");
        installed(&home, "0.4.2");
        installed(&home, "0.4.3");
        let kit = kit(&dir, "0.4.2");
        let (said, _, _) = run_in(&kit, &home, &["+0.4.3", "build", "--offline"]);
        assert_eq!(said, "fennec 0.4.3: build --offline\n");
        assert!(!kit.join("kit.lock").exists());
        let (said, _, _) = run_in(&dir, &home, &["--offline", "+0.4.2", "run"]);
        assert_eq!(said, "fennec 0.4.2: run\n");
        let (_, why, code) = run_in(&dir, &home, &["+0.9.9", "--offline", "run"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("0.9.9 isn't installed") || why.contains("no releases here"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The launcher's `fennec` runs a toolchain that's installed for a kit pinned already, for
    /// `+0.4.2`, and for a script outside a kit, all by itself, with nothing beside it. Everything
    /// else, its own commands and a kit to pin the first time, it hands to `fennec-setup`, beside it.
    #[test]
    fn fennec_runs_what_is_ready_by_itself_and_hands_the_rest_to_fennec_setup() {
        let dir = scratch("fast-path");
        let home = dir.join("home");
        installed(&home, "0.4.2");
        let alone = dir.join("bin/fennec");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_fennec-launcher"), &alone).unwrap();
        let kit = kit(&dir, "0.4.2");
        let fennec = |at: &Path, args: &[&str]| {
            let output = std::process::Command::new(&alone)
                .args(args)
                .current_dir(at)
                .env("FENNEC_HOME", &home)
                .env_remove("FENNEC_OFFLINE")
                .output()
                .unwrap();
            (
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )
        };
        let (_, why) = fennec(&kit, &["run"]);
        assert!(why.contains("fennec-setup"), "{why}");
        assert!(!kit.join("kit.lock").exists());
        // Pinned, as `fennec-setup` pins a kit the first time.
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        launcher(&dir, &public).toolchain_for(&kit).unwrap();
        assert_eq!(fennec(&kit, &["run", "main.fen"]).0, "fennec 0.4.2: run main.fen\n");
        assert_eq!(fennec(&kit, &["+0.4.2", "update"]).0, "fennec 0.4.2: update\n");
        assert_eq!(fennec(&dir, &["fmt"]).0, "fennec 0.4.2: fmt\n");
        for its_own in [&["toolchain", "list"][..], &["update"], &["+0.9.9", "run"]] {
            let (_, why) = fennec(&kit, its_own);
            assert!(why.contains("fennec-setup"), "{its_own:?}: {why}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `--version` chooses for a script outside a kit, and a kit's `kit.toml` is what chooses in one.
    #[test]
    fn a_version_flag_works_only_outside_a_kit() {
        let dir = scratch("version-flag");
        let home = dir.join("home");
        installed(&home, "0.4.2");
        let loose = dir.join("scripts");
        std::fs::create_dir_all(&loose).unwrap();
        let (said, _, _) = run_in(&loose, &home, &["--version", "0.4.2", "run", "x.fen", "--version", "1"]);
        assert_eq!(said, "fennec 0.4.2: run x.fen --version 1\n");
        let kit = kit(&dir, "0.4.2");
        let inside = kit.join("src");
        let (_, why, code) = run_in(&inside, &home, &["--version", "0.4.2", "run"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("`--version` is for scripts outside a kit"), "{why}");
        assert!(why.contains("+0.4.2"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The version for scripts outside a kit, set once; with none set, the newest stable one
    /// installed, and with none installed, it says how to get one.
    #[test]
    fn fennec_default_sets_the_version_for_scripts() {
        let dir = scratch("default-command");
        let home = dir.join("home");
        let loose = dir.join("scripts");
        std::fs::create_dir_all(&loose).unwrap();
        let (_, why, code) = run_in(&loose, &home, &["run", "x.fen"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("`fennec toolchain install --latest` installs the newest"), "{why}");
        installed(&home, "0.4.2");
        assert_eq!(run_in(&loose, &home, &["run", "x.fen"]).0, "fennec 0.4.2: run x.fen\n");
        let (_, why, code) = run_in(&loose, &home, &["default"]);
        assert_eq!(code, Some(1), "{why}");
        assert!(why.contains("the newest stable one installed runs"), "{why}");
        assert_eq!(run_in(&loose, &home, &["default", "0.4.2"]).2, Some(0));
        assert_eq!(run_in(&loose, &home, &["default"]).0, "0.4.2\n");
        assert_eq!(run_in(&loose, &home, &["run", "x.fen"]).0, "fennec 0.4.2: run x.fen\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With no default set, a script outside a kit runs with the newest stable version installed,
    /// by its numbers, never a prerelease; a default set wins. `fennec new` makes a kit with that
    /// version, wherever it's run, and `toolchain list` says which version is for scripts and
    /// which this kit asks for.
    #[test]
    fn outside_a_kit_the_newest_stable_version_installed_runs() {
        let dir = scratch("newest");
        let home = dir.join("home");
        for version in ["0.4.2", "0.10.0", "0.9.1", "0.11.0-rc.1"] {
            installed(&home, version);
        }
        let loose = dir.join("scripts");
        std::fs::create_dir_all(&loose).unwrap();
        assert_eq!(run_in(&loose, &home, &["run", "x.fen"]).0, "fennec 0.10.0: run x.fen\n");
        assert_eq!(run_in(&loose, &home, &["new", "app"]).0, "fennec 0.10.0: new app\n");
        let kit = kit(&dir, "0.4.2");
        assert_eq!(run_in(&kit, &home, &["new", "tool"]).0, "fennec 0.10.0: new tool\n");
        assert_eq!(run_in(&kit, &home, &["+0.9.1", "new", "tool"]).0, "fennec 0.9.1: new tool\n");
        let listed = run_in(&kit, &home, &["toolchain", "list"]).0;
        assert_eq!(listed, "0.4.2 (this kit)\n0.9.1\n0.10.0 (for scripts)\n0.11.0-rc.1\n");
        assert_eq!(run_in(&loose, &home, &["default", "0.9.1"]).2, Some(0));
        assert_eq!(run_in(&loose, &home, &["run", "x.fen"]).0, "fennec 0.9.1: run x.fen\n");
        let listed = run_in(&loose, &home, &["toolchain", "list"]).0;
        assert_eq!(listed, "0.4.2\n0.9.1 (default)\n0.10.0\n0.11.0-rc.1\n");
        // Only prereleases installed: none is for scripts.
        let early = dir.join("early");
        installed(&early, "0.11.0-rc.1");
        let (_, why, code) = run_in(&loose, &early, &["run", "x.fen"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("no stable version of Fennec is installed"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `toolchain install --latest` asks what's newest, which two of the keys built in have to have
    /// signed: there are none yet, so it can't tell, wherever it would ask, and installs nothing.
    #[test]
    fn toolchain_install_latest_installs_only_a_signed_newest() {
        let dir = scratch("install-latest");
        let (pair, _) = key();
        let (other, _) = key();
        release(&dir.join("dist"), "0.4.3", &pair);
        newest_in(&dir.join("dist"), next_number(), ("0.4.3", "0.4.3"), &[], GOOD, &[&pair, &other]);
        let install = |dist: &str| {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_fennec-launcher"))
                .args(["toolchain", "install", "--latest"])
                .current_dir(&dir)
                .env("FENNEC_HOME", dir.join("home"))
                .env("FENNEC_DIST", dist)
                .env_remove("FENNEC_OFFLINE")
                .output()
                .unwrap();
            (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
        };
        let cant = "trusts 0 release keys, and what's newest has to be signed by 2, so it can't tell what's newest yet";
        let (installed, said) = install(&dir.join("dist").display().to_string());
        assert!(!installed && said.contains(cant), "{said}");
        let (installed, said) = install(&serve(dir.join("dist")));
        assert!(!installed && said.contains(cant), "{said}");
        assert!(!dir.join("home/toolchains/0.4.3").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A launcher release of `version` in `launchers`, laid out as the bucket is, signed in the
    /// launcher's namespace by each of `signers`, one signature after another, and named the newest
    /// in a `newest` they sign too.
    /// Its programs say which they are; `programs` picks which it holds.
    fn launcher_release(
        launchers: &Path,
        version: &str,
        programs: &[&str],
        namespace: &str,
        signers: &[&Ed25519KeyPair],
    ) {
        let folder = launchers.join(format!("v{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        let top = format!("fennec-launcher-v{version}-{TARGET}");
        let mut entries = vec![(format!("{top}/"), 0o755, Vec::new(), b'5')];
        for program in programs {
            entries.push((format!("{top}/{program}"), 0o755, launcher_program(program, version), b'0'));
        }
        let entries: Vec<(&str, u32, &[u8], u8)> = entries
            .iter()
            .map(|(name, mode, bytes, kind)| (name.as_str(), *mode, bytes.as_slice(), *kind))
            .collect();
        let archive = tar_gz(&entries);
        let file = format!("{top}.tar.gz");
        std::fs::write(folder.join(&file), &archive).unwrap();
        let manifest = Manifest::of_archives(Kind::Launcher, version, &[(file, archive)]).unwrap().write();
        let name = format!("fennec-launcher-v{version}.manifest");
        std::fs::write(folder.join(&name), &manifest).unwrap();
        let signatures: String =
            signers.iter().map(|pair| sign(pair, namespace, manifest.as_bytes())).collect();
        std::fs::write(folder.join(format!("{name}.sig")), signatures).unwrap();
        newest_in(launchers, next_number(), (version, version), &[], GOOD, signers);
    }

    /// One of a test's launcher release's programs: a script saying which it is.
    fn launcher_program(program: &str, version: &str) -> Vec<u8> {
        format!("#!/bin/sh\necho \"{program} {version}\"\n").into_bytes()
    }

    /// A Fennec folder with a launcher installed in `bin`, as an installer leaves one, each of its
    /// programs saying `old`. Gives back its `fennec-setup`, which runs `self update`.
    fn installed_launcher(home: &Path) -> PathBuf {
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for program in PROGRAMS {
            std::fs::write(bin.join(program), b"old").unwrap();
        }
        bin.join("fennec-setup")
    }

    /// `fennec self update` replaces the launcher installed in Fennec's folder, all three of its
    /// programs, only with a newer launcher release that two of the keys it trusts signed, and
    /// leaves each as it was when it doesn't.
    #[test]
    fn self_update_installs_only_a_newer_launcher_two_keys_signed() {
        let dir = scratch("self-update");
        let (first, one) = key();
        let (second, two) = key();
        let launchers = dir.join("launchers");
        let running = installed_launcher(&dir.join("home"));
        let bin = dir.join("home/bin");
        let updater = Launcher { trusted: vec![one.clone(), two], ..launcher(&dir, &one) };
        let update = |from: &str, this: &str| updater.self_update(from, &running, this);
        let folder = launchers.display().to_string();
        let programs =
            || PROGRAMS.map(|program| String::from_utf8(std::fs::read(bin.join(program)).unwrap()).unwrap());
        let old = PROGRAMS.map(|_| "old".to_owned());
        let all = PROGRAMS;
        // One key, even signing twice, isn't two.
        for signers in [&[&first][..], &[&first, &first]] {
            launcher_release(&launchers, "0.0.2", &all, "fennec-launcher", signers);
            let said = update(&folder, "0.0.1").unwrap_err();
            assert!(said.contains("signed by 1 of the 2 keys") && said.contains("needs 2"), "{said}");
            assert_eq!(programs(), old);
        }
        // Signatures for a toolchain never count for a launcher.
        launcher_release(&launchers, "0.0.2", &all, "fennec-toolchain", &[&first, &second]);
        let said = update(&folder, "0.0.1").unwrap_err();
        assert!(said.contains("signed by 0 of the 2 keys"), "{said}");
        // An archive changed after the release was signed.
        launcher_release(&launchers, "0.0.2", &all, "fennec-launcher", &[&first, &second]);
        let archive = launchers.join(format!("v0.0.2/fennec-launcher-v0.0.2-{TARGET}.tar.gz"));
        let mut bytes = std::fs::read(&archive).unwrap();
        bytes[20] ^= 1;
        std::fs::write(&archive, bytes).unwrap();
        let said = update(&folder, "0.0.1").unwrap_err();
        assert!(said.contains("has the hash"), "{said}");
        // A release without `fennec-fetch` would leave a launcher that can't fetch.
        launcher_release(
            &launchers,
            "0.0.2",
            &["fennec", "fennec-setup"],
            "fennec-launcher",
            &[&first, &second],
        );
        let said = update(&folder, "0.0.1").unwrap_err();
        assert!(said.contains("has no `fennec-fetch` to run"), "{said}");
        assert_eq!(programs(), old);
        // Signed by both, and fetched from a mirror's address through `fennec-fetch`.
        launcher_release(&launchers, "0.0.2", &all, "fennec-launcher", &[&first, &second]);
        let mirror = serve(launchers.clone());
        assert_eq!(update(&mirror, "0.0.1").unwrap(), "the launcher: 0.0.1 → 0.0.2\n");
        let new = all.map(|program| String::from_utf8(launcher_program(program, "0.0.2")).unwrap());
        assert_eq!(programs(), new);
        assert_eq!(ran(&bin.join("fennec"), "x"), ("fennec 0.0.2\n".to_owned(), Some(0)));
        let mut left: Vec<String> = std::fs::read_dir(&bin)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let mut sorted = all.to_vec();
        sorted.sort_unstable();
        assert_eq!(left, sorted);
        assert_eq!(update(&folder, "0.0.2").unwrap(), "the launcher is 0.0.2, the newest, already\n");
        // A mirror can't roll the launcher back by calling an older one the latest.
        let said = update(&folder, "0.0.3").unwrap_err();
        assert!(said.contains("0.0.2, is older than this one, 0.0.3"), "{said}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `fennec self version` says the launcher's own version, with nothing installed and nothing
    /// fetched: the install scripts ask it, so they never put an older launcher over a newer one.
    #[test]
    fn self_version_says_the_launchers_own_version() {
        let dir = scratch("self-version");
        let (said, why, code) = run_in(&dir, &dir.join("home"), &["self", "version"]);
        assert_eq!((said.as_str(), code), (concat!(env!("CARGO_PKG_VERSION"), "\n"), Some(0)), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Before fetching anything, `fennec self update` refuses when no launcher release could be
    /// trusted, when it mayn't fetch, and when the launcher running isn't the one installed.
    #[test]
    fn self_update_refuses_before_fetching_what_it_couldnt_install() {
        let dir = scratch("self-update-refused");
        let (_, one) = key();
        let (_, two) = key();
        let running = installed_launcher(&dir.join("home"));
        let nowhere = dir.join("no launchers here").display().to_string();
        let alone = Launcher { trusted: vec![one.clone()], ..launcher(&dir, &one) };
        let said = alone.self_update(&nowhere, &running, "0.0.1").unwrap_err();
        assert!(said.contains("trusts 1 release key, and a new launcher has to be signed by 2"), "{said}");
        let both = Launcher { trusted: vec![one.clone(), two], ..launcher(&dir, &one) };
        let offline = Launcher { offline: true, ..both };
        let said = offline.self_update(&nowhere, &running, "0.0.1").unwrap_err();
        assert!(said.contains("--offline"), "{said}");
        let both = Launcher { offline: false, ..offline };
        let elsewhere = installed_launcher(&dir.join("elsewhere"));
        let said = both.self_update(&nowhere, &elsewhere, "0.0.1").unwrap_err();
        assert!(
            said.contains("not the one installed in") && said.contains("doesn't replace itself"),
            "{said}"
        );
        let said = both.self_update(&nowhere, &running, "0.0.1").unwrap_err();
        assert!(said.contains("couldn't read") && said.contains("newest"), "{said}");
        // The launcher people install trusts the release keys alone, and there are none yet.
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_fennec-launcher"))
            .args(["self", "update"])
            .current_dir(&dir)
            .env("FENNEC_HOME", dir.join("home"))
            .env("FENNEC_LAUNCHER_DIST", &nowhere)
            .env_remove("FENNEC_OFFLINE")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && said.contains("trusts 0 release keys"), "{said}");
        assert_eq!(std::fs::read(&running).unwrap(), b"old");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The launcher starts as fast as a program can: on macOS it loads no framework, since the
    /// Security framework that checking certificates needs costs every start milliseconds. Nor
    /// does `fennec-setup`. Only `fennec-fetch` loads it, when something is fetched.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_launcher_loads_nothing_for_https() {
        let linked = |program: &str| {
            let listed = std::process::Command::new("otool").args(["-L", program]).output().unwrap();
            assert!(listed.status.success(), "{}", String::from_utf8_lossy(&listed.stderr));
            String::from_utf8_lossy(&listed.stdout).into_owned()
        };
        for program in [env!("CARGO_BIN_EXE_fennec-launcher"), env!("CARGO_BIN_EXE_fennec-setup")] {
            let linked = linked(program);
            assert!(!linked.contains(".framework/"), "{linked}");
        }
        assert!(linked(env!("CARGO_BIN_EXE_fennec-fetch")).contains("Security.framework"));
    }

    /// A build of your own, linked as `dev`, runs for a kit asking for it, and for `+dev`, with
    /// nothing fetched or pinned; unlinking it leaves the build where it is. Handed `new`, it's
    /// told the name it's linked as, for the kit it makes to ask for.
    #[test]
    fn a_linked_build_runs_as_it_is() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("link");
        let home = dir.join("home");
        let build = dir.join("checkout/target/release");
        std::fs::create_dir_all(&build).unwrap();
        let kit = kit(&dir, "dev");
        let (_, why, code) = run_in(&kit, &home, &["run"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("`fennec toolchain link dev <path>`"), "{why}");
        let (_, why, code) = run_in(&dir, &home, &["toolchain", "link", "dev", &build.to_string_lossy()]);
        assert_eq!(code, Some(1));
        assert!(why.contains("there's no `fennec`"), "{why}");
        let says =
            "#!/bin/sh\necho \"fennec dev: $*${FENNEC_LINKED_AS:+ (linked as $FENNEC_LINKED_AS)}\"\nexit 3\n";
        std::fs::write(build.join("fennec"), says).unwrap();
        std::fs::set_permissions(build.join("fennec"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let fennec = build.join("fennec").to_string_lossy().into_owned();
        assert_eq!(run_in(&dir, &home, &["toolchain", "link", "dev", &fennec]).2, Some(0));
        assert_eq!(run_in(&kit, &home, &["run", "x"]).0, "fennec dev: run x\n");
        assert!(!kit.join("kit.lock").exists());
        assert_eq!(run_in(&dir, &home, &["+dev", "build"]).0, "fennec dev: build\n");
        assert_eq!(run_in(&kit, &home, &["+dev", "new", "app"]).0, "fennec dev: new app (linked as dev)\n");
        assert_eq!(run_in(&dir, &home, &["default", "dev"]).2, Some(0));
        assert_eq!(run_in(&kit, &home, &["new", "app"]).0, "fennec dev: new app (linked as dev)\n");
        assert_eq!(run_in(&dir, &home, &["run", "x"]).0, "fennec dev: run x\n");
        let listed = run_in(&dir, &home, &["toolchain", "list"]).0;
        assert_eq!(listed, format!("dev → {} (default)\n", build.display()));
        assert_eq!(run_in(&dir, &home, &["toolchain", "remove", "dev"]).2, Some(0));
        assert!(build.join("fennec").is_file());
        assert_eq!(run_in(&kit, &home, &["run"]).2, Some(1));
        let (_, why, _) = run_in(&dir, &home, &["toolchain", "link", "Dev", &fennec]);
        assert!(why.contains("can't name a linked build"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The release workflow makes its archives with `tar czf`, which on macOS adds headers for
    /// files' attributes and `._` files, and on Linux GNU's long names.
    #[test]
    fn an_archive_made_by_the_systems_tar_unpacks() {
        let dir = scratch("tar");
        let (pair, public) = key();
        let top = format!("fennec-v0.4.2-{TARGET}");
        let deep = dir.join(&top).join("llvm").join("a".repeat(60)).join("b".repeat(60));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(dir.join(&top).join("fennec"), script("0.4.2")).unwrap();
        std::fs::write(deep.join("tool"), b"tool").unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir.join(&top).join("fennec"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let made = std::process::Command::new("tar")
            .arg("czf")
            .arg("archive.tar.gz")
            .arg(&top)
            .current_dir(&dir)
            .status();
        assert!(made.unwrap().success());
        let archive = std::fs::read(dir.join("archive.tar.gz")).unwrap();
        release_of(&dir.join("dist"), "0.4.2", &archive, &pair);
        let launcher = launcher(&dir, &public);
        launcher.ensure("0.4.2", None).unwrap();
        assert_eq!(ran(&launcher.command("0.4.2"), "x").0, "fennec 0.4.2: x\n");
        let installed = launcher.home.join("toolchains/0.4.2/llvm").join("a".repeat(60)).join("b".repeat(60));
        assert_eq!(std::fs::read(installed.join("tool")).unwrap(), b"tool");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Serves the files under `dir` over plain HTTP on this machine, as a release page does: each
    /// archive by a redirect to where it really is, and the rest whole, in chunks.
    fn serve(dir: PathBuf) -> String {
        use std::io::{BufRead as _, BufReader, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                while reader.read_line(&mut String::new()).unwrap_or(0) > 2 {}
                let path = line.split(' ').nth(1).unwrap_or("/").to_owned();
                let mut stream = stream;
                if let Some(real) = path.strip_prefix("/elsewhere") {
                    let bytes = std::fs::read(dir.join(real.trim_start_matches('/'))).unwrap_or_default();
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
                    for chunk in bytes.chunks(1000) {
                        let _ = write!(stream, "{:x}\r\n", chunk.len());
                        let _ = stream.write_all(chunk);
                        let _ = stream.write_all(b"\r\n");
                    }
                    let _ = stream.write_all(b"0\r\n\r\n");
                } else if path.ends_with(".tar.gz") {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 302 Found\r\nLocation: /elsewhere{path}\r\nContent-Length: 0\r\n\r\n"
                    );
                } else if let Ok(bytes) = std::fs::read(dir.join(path.trim_start_matches('/'))) {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len());
                    let _ = stream.write_all(&bytes);
                } else {
                    let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                }
            }
        });
        address
    }

    #[test]
    fn a_release_is_fetched_from_a_mirror_through_its_redirects() {
        let dir = scratch("web");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let mirror = Launcher { dist: format!("{}/", serve(dir.join("dist"))), ..launcher(&dir, &public) };
        let kit = kit(&dir, "0.4.2");
        assert_eq!(ran(&mirror.toolchain_for(&kit).unwrap(), "x").0, "fennec 0.4.2: x\n");
        assert!(mirror.ensure("0.4.3", None).unwrap_err().contains("404"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fennec_update_moves_the_pin_to_what_kit_toml_asks_for() {
        let dir = scratch("update");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        release(&dir.join("dist"), "0.4.3", &pair);
        let kit = kit(&dir, "0.4.2");
        let launcher = launcher(&dir, &public);
        assert_eq!(launcher.update(&kit, false).unwrap(), "kit.lock: Fennec 0.4.2\n");
        assert_eq!(launcher.update(&kit, false).unwrap(), "kit.lock pins Fennec 0.4.2 already\n");
        std::fs::write(kit.join("kit.toml"), "name = \"game\"\nversion = \"0.1.0\"\nfennec = \"0.4.3\"\n")
            .unwrap();
        assert!(launcher.toolchain_for(&kit).is_err());
        assert_eq!(launcher.update(&kit, false).unwrap(), "kit.lock: Fennec 0.4.2 → 0.4.3\n");
        assert_eq!(ran(&launcher.toolchain_for(&kit).unwrap(), "x").0, "fennec 0.4.3: x\n");
        assert!(launcher.update(&dir, false).unwrap_err().contains("isn't in a kit"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What's newest is what two of the keys say in `newest`, and only `--latest` asks. A
    /// `newest` signed by one key isn't taken, and the release it names has to be signed too. From
    /// a mirror's address, it's fetched through `fennec-fetch`, beside the launcher, which says why
    /// a file couldn't be fetched.
    #[test]
    fn only_latest_asks_whats_newest_and_the_answer_has_to_be_signed() {
        let dir = scratch("latest");
        let (pair, public) = key();
        let (other, other_public) = key();
        let dist = dir.join("dist");
        release(&dist, "0.4.2", &pair);
        release(&dist, "0.4.3", &pair);
        newest_in(&dist, next_number(), ("0.4.3", "0.4.3"), &[], GOOD, &[&pair, &other]);
        let kit = kit(&dir, "0.4.2");
        let fresh = |dir: &Path| Launcher {
            trusted: vec![public.clone(), other_public.clone(), other_key().1.clone()],
            ..launcher(dir, &public)
        };
        let launcher = fresh(&dir);
        launcher.toolchain_for(&kit).unwrap();
        assert_eq!(launcher.latest().unwrap(), "0.4.3");
        // Asking moves nothing: the kit runs what it's pinned to until `fennec update --latest`.
        assert_eq!(ran(&launcher.toolchain_for(&kit).unwrap(), "x").0, "fennec 0.4.2: x\n");
        assert_eq!(launcher.update(&kit, true).unwrap(), "kit.lock: Fennec 0.4.2 → 0.4.3\n");
        assert!(std::fs::read_to_string(kit.join("kit.toml")).unwrap().contains("fennec = \"0.4.3\"\n"));
        assert_eq!(ran(&launcher.toolchain_for(&kit).unwrap(), "x").0, "fennec 0.4.3: x\n");
        let offline = Launcher { offline: true, ..fresh(&dir) };
        assert!(offline.latest().unwrap_err().contains("--offline"));
        // One key isn't two, and a release signed by a stranger and one key trusted isn't one,
        // named newest or not.
        newest_in(&dist, next_number(), ("0.4.3", "0.4.3"), &[], GOOD, &[&pair, &pair]);
        assert!(launcher.latest().unwrap_err().contains("`newest` is signed by 1 of the 3 keys"));
        let (stranger, _) = key();
        release(&dist, "0.5.0", &stranger);
        newest_in(&dist, next_number(), ("0.5.0", "0.5.0"), &[], GOOD, &[&pair, &other]);
        assert!(launcher.latest().unwrap_err().contains("toolchain release is signed by 1 of"));
        let mirror = Launcher { dist: serve(dist.clone()), ..fresh(&dir) };
        assert!(mirror.latest().unwrap_err().contains("toolchain release is signed by 1 of"));
        let nowhere = Launcher { dist: format!("{}/nothing-here", serve(dist.clone())), ..fresh(&dir) };
        assert!(nowhere.latest().unwrap_err().contains("404"));
        newest_in(&dist, next_number(), ("0.4.3", "0.4.3"), &[], GOOD, &[&pair, &other]);
        assert_eq!(mirror.latest().unwrap(), "0.4.3");
        // Signed as newest, a release older than the kit's doesn't move it back.
        release(&dist, "0.4.1", &pair);
        newest_in(&dist, next_number(), ("0.4.1", "0.4.1"), &[], GOOD, &[&pair, &other]);
        let back = launcher.update(&kit, true).unwrap_err();
        assert!(back.contains("the newest release, 0.4.1, is older than the 0.4.3"), "{back}");
        assert!(std::fs::read_to_string(kit.join("kit.toml")).unwrap().contains("fennec = \"0.4.3\"\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `newest`'s number only goes up: one lower than the one read before is refused, so a mirror
    /// can't hand back an older one. One past the day it's good for is refused by what asks what's
    /// newest, so a mirror can't keep handing over the last it had, but what's installed runs. A
    /// release it withdraws isn't installed, run or pinned, and is marked in the list.
    #[test]
    fn newest_only_rises_expires_and_withdraws() {
        let dir = scratch("newest-signed");
        let (pair, public) = key();
        let (other, other_public) = key();
        let dist = dir.join("dist");
        for version in ["0.4.2", "0.4.3"] {
            release(&dist, version, &pair);
        }
        let trusted = vec![public.clone(), other_public, other_key().1.clone()];
        let launcher = Launcher { trusted, ..launcher(&dir, &public) };
        let signed = [&pair, &other];
        newest_in(&dist, 20, ("0.4.3", "0.4.3"), &[], GOOD, &signed);
        assert_eq!(launcher.latest().unwrap(), "0.4.3");
        newest_in(&dist, 19, ("0.4.2", "0.4.2"), &[], GOOD, &signed);
        let older = launcher.latest().unwrap_err();
        assert!(older.contains("`newest` given is number 19, older than number 20 read before"), "{older}");
        let kit = kit(&dir, "0.4.2");
        launcher.toolchain_for(&kit).unwrap();
        newest_in(&dist, 21, ("0.4.3", "0.4.3"), &[], "2020-01-01", &signed);
        let expired = launcher.latest().unwrap_err();
        assert!(expired.contains("`newest` given, number 21, was good until 2020-01-01"), "{expired}");
        assert_eq!(
            ran(&launcher.toolchain_for(&kit).unwrap(), "x").0,
            "fennec 0.4.2: x\n",
            "what's installed runs"
        );
        // Still number 21 read: the one before it is refused.
        newest_in(&dist, 20, ("0.4.3", "0.4.3"), &[], GOOD, &signed);
        assert!(launcher.latest().unwrap_err().contains("older than number 21"));
        newest_in(&dist, 22, ("0.4.3", "0.4.3"), &["0.4.2"], GOOD, &signed);
        assert_eq!(launcher.latest().unwrap(), "0.4.3");
        let withdrawn = "Fennec 0.4.2 is withdrawn: the release keys took it back, for a fault found in it, so it isn't installed, run or pinned; Fennec 0.4.3 is the newest, and `fennec update --latest` moves a kit to it";
        assert_eq!(launcher.toolchain_for(&kit).unwrap_err(), withdrawn);
        assert_eq!(launcher.update(&kit, false).unwrap_err(), withdrawn);
        assert!(launcher.withdrawn("0.4.2") && !launcher.withdrawn("0.4.3"));
        std::fs::remove_dir_all(dir.join("home/toolchains/0.4.2")).unwrap();
        assert_eq!(launcher.install("0.4.2", None).unwrap_err(), withdrawn);
        assert_eq!(launcher.update(&kit, true).unwrap(), "kit.lock: Fennec 0.4.2 → 0.4.3\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A key `newest` revokes, as one known to be stolen, counts for nothing once the launcher has
    /// read that `newest`: not for a toolchain, a launcher or the next `newest`. What it installed
    /// before still runs, as pinned.
    #[test]
    fn a_revoked_key_counts_for_nothing_once_newest_says_so() {
        let dir = scratch("revoked");
        let (stolen, stolen_public) = key();
        let (third, third_public) = key();
        let (other, other_public) = other_key();
        let dist = dir.join("dist");
        release(&dist, "0.4.2", &stolen);
        let trusted = vec![stolen_public.clone(), other_public.clone(), third_public];
        let launcher = Launcher { trusted, ..launcher(&dir, &stolen_public) };
        newest_in(&dist, 1, ("0.4.2", "0.4.2"), &[], GOOD, &[&stolen, &third]);
        assert_eq!(launcher.latest().unwrap(), "0.4.2");
        let kit = kit(&dir, "0.4.2");
        launcher.toolchain_for(&kit).unwrap();
        let revoking = Newest {
            number: 2,
            expires: Day::parse(GOOD).unwrap(),
            toolchain: "0.4.2".to_owned(),
            launcher: "0.4.2".to_owned(),
            withdrawn: Vec::new(),
            revoked: vec![super::signing::line_of(&stolen)],
        };
        newest_written(&dist, &revoking, &[other, &third]);
        // Read, it counts at once: 0.4.2, signed by the stolen key and one other, isn't signed now.
        let refused = launcher.latest().unwrap_err();
        assert!(refused.contains("toolchain release is signed by 1 of the 2 keys"), "{refused}");
        // Signed by the stolen key and one other: one of the two left.
        release(&dist, "0.4.3", &stolen);
        let refused = launcher.install("0.4.3", None).unwrap_err();
        assert!(refused.contains("signed by 1 of the 2 keys"), "{refused}");
        newest_in(&dist, 3, ("0.4.3", "0.4.3"), &[], GOOD, &[&stolen, other]);
        let refused = launcher.latest().unwrap_err();
        assert!(refused.contains("`newest` is signed by 1 of the 2 keys"), "{refused}");
        assert_eq!(
            ran(&launcher.toolchain_for(&kit).unwrap(), "x").0,
            "fennec 0.4.2: x\n",
            "what's installed runs"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An archive bigger than its signed manifest says isn't read whole, and a toolchain in a folder
    /// others can write to isn't run, as anyone could have put it there.
    #[test]
    #[cfg(unix)]
    fn an_archive_too_big_or_a_toolchain_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("bounded");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let archive = dir.join(format!("dist/v0.4.2/fennec-v0.4.2-{TARGET}.tar.gz"));
        let mut bigger = std::fs::read(&archive).unwrap();
        bigger.extend_from_slice(b"and more besides");
        std::fs::write(&archive, bigger).unwrap();
        let kit = kit(&dir, "0.4.2");
        let refused = launcher(&dir, &public).toolchain_for(&kit).unwrap_err();
        assert!(refused.contains("bigger than the"), "{refused}");
        let home = dir.join("home");
        installed(&home, "0.4.3");
        let folder = home.join("toolchains/0.4.3");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).unwrap();
        let (_, why, code) = run_in(&dir, &home, &["--offline", "+0.4.3", "run"]);
        assert_eq!(code, Some(1));
        assert!(why.contains("where others could write to it"), "{why}");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A toolchain's files are held to what it was installed with. One whose file is gone or of
    /// another size isn't run, and says so; `fennec toolchain install` holds each file to its hash
    /// too, and installs again over what isn't whole. A swap of the same size runs until then: a
    /// command checks sizes only, which reads no file.
    #[test]
    fn a_damaged_toolchain_isnt_run_and_toolchain_install_mends_it() {
        let dir = scratch("mended");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let kit = kit(&dir, "0.4.2");
        let launcher = launcher(&dir, &public);
        let command = launcher.toolchain_for(&kit).unwrap();
        let signed = std::fs::read(&command).unwrap();
        let notice = dir.join("home/toolchains/0.4.2/licenses/notice.txt");
        let damaged = |path: &str| {
            format!(
                "the Fennec 0.4.2 installed isn't whole, so it isn't run: its `{path}` isn't as it was installed; `fennec toolchain install 0.4.2` installs it again"
            )
        };
        let mut swapped = signed.clone();
        swapped.extend_from_slice(b"echo swapped\n");
        for broken in [Some(swapped), None] {
            match &broken {
                Some(bytes) => std::fs::write(&command, bytes).unwrap(),
                None => std::fs::remove_file(&command).unwrap(),
            }
            assert_eq!(launcher.toolchain_for(&kit).unwrap_err(), damaged("fennec"));
            launcher.mend("0.4.2").unwrap();
            assert_eq!(std::fs::read(&command).unwrap(), signed);
            assert_eq!(
                ran(&launcher.toolchain_for(&kit).unwrap(), "run"),
                ("fennec 0.4.2: run\n".to_owned(), Some(3))
            );
        }
        std::fs::write(&notice, b"ballot").unwrap();
        assert_eq!(launcher.toolchain_for(&kit).unwrap(), command, "a swap of the same size runs");
        launcher.mend("0.4.2").unwrap();
        assert_eq!(std::fs::read_to_string(&notice).unwrap(), "notice");
        // Whole, it's left as it is, and nothing is fetched.
        std::fs::remove_dir_all(dir.join("dist")).unwrap();
        launcher.mend("0.4.2").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A version's folder with no manifest, as a remove stopped part way left, can be installed
    /// over and removed, and what stopped installs and removes leave goes once it's an hour old.
    #[test]
    fn a_folder_with_no_manifest_is_installed_over_or_removed_and_leftovers_go() {
        let dir = scratch("unmade");
        let (pair, public) = key();
        release(&dir.join("dist"), "0.4.2", &pair);
        let launcher = launcher(&dir, &public);
        let toolchains = dir.join("home/toolchains");
        launcher.mend("0.4.2").unwrap();
        std::fs::remove_file(toolchains.join("0.4.2/manifest")).unwrap();
        assert_eq!(launcher.installed(), Vec::<String>::new());
        launcher.mend("0.4.2").unwrap();
        assert_eq!(launcher.installed(), ["0.4.2"]);
        std::fs::remove_file(toolchains.join("0.4.2/manifest")).unwrap();
        launcher.remove("0.4.2").unwrap();
        assert!(!toolchains.join("0.4.2").exists());
        // An install's and a remove's leftovers, one old and one not.
        let old = toolchains.join(".0.4.3.4242.removed");
        let new = toolchains.join(".0.4.3.4343");
        for folder in [&old, &new] {
            std::fs::create_dir_all(folder.join("lib")).unwrap();
        }
        let hours_ago = std::time::SystemTime::now() - std::time::Duration::from_hours(2);
        std::fs::File::open(&old).unwrap().set_modified(hours_ago).unwrap();
        launcher.mend("0.4.2").unwrap();
        assert!(!old.exists() && new.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A zip of stored entries, each a name, the Unix mode it was made with, and its bytes, as a
    /// zip made on Unix holds them.
    fn stored_zip(entries: &[(&str, u32, &[u8])]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut listed = Vec::new();
        for (name, mode, bytes) in entries {
            let offset = u32::try_from(zip.len()).unwrap();
            let size = u32::try_from(bytes.len()).unwrap();
            let length = u16::try_from(name.len()).unwrap();
            zip.extend_from_slice(&[0x50, 0x4b, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            zip.extend_from_slice(&size.to_le_bytes());
            zip.extend_from_slice(&size.to_le_bytes());
            zip.extend_from_slice(&length.to_le_bytes());
            zip.extend_from_slice(&[0, 0]);
            zip.extend_from_slice(name.as_bytes());
            zip.extend_from_slice(bytes);
            listed.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 3, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            listed.extend_from_slice(&size.to_le_bytes());
            listed.extend_from_slice(&size.to_le_bytes());
            listed.extend_from_slice(&length.to_le_bytes());
            listed.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            listed.extend_from_slice(&(mode << 16).to_le_bytes());
            listed.extend_from_slice(&offset.to_le_bytes());
            listed.extend_from_slice(name.as_bytes());
        }
        let start = u32::try_from(zip.len()).unwrap();
        let count = u16::try_from(entries.len()).unwrap();
        let listed_size = u32::try_from(listed.len()).unwrap();
        zip.extend(listed);
        zip.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0]);
        zip.extend_from_slice(&count.to_le_bytes());
        zip.extend_from_slice(&count.to_le_bytes());
        zip.extend_from_slice(&listed_size.to_le_bytes());
        zip.extend_from_slice(&start.to_le_bytes());
        zip.extend_from_slice(&[0, 0]);
        zip
    }

    #[test]
    fn a_zip_made_by_the_systems_zip_unpacks() {
        let dir = scratch("zip");
        let (pair, public) = key();
        let top = format!("fennec-v0.4.2-{TARGET}");
        std::fs::create_dir_all(dir.join(&top).join("llvm/bin")).unwrap();
        std::fs::write(dir.join(&top).join("fennec"), script("0.4.2")).unwrap();
        std::fs::write(dir.join(&top).join("llvm/bin/opt"), "opt ".repeat(1000)).unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir.join(&top).join("fennec"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let made = std::process::Command::new("zip")
            .args(["-q", "-r", "archive.zip"])
            .arg(&top)
            .current_dir(&dir)
            .status();
        assert!(made.unwrap().success());
        release_as(
            &dir.join("dist"),
            "0.4.2",
            &std::fs::read(dir.join("archive.zip")).unwrap(),
            "zip",
            &pair,
        );
        let launcher = launcher(&dir, &public);
        launcher.ensure("0.4.2", None).unwrap();
        assert_eq!(ran(&launcher.command("0.4.2"), "x").0, "fennec 0.4.2: x\n");
        let opt = std::fs::read_to_string(launcher.home.join("toolchains/0.4.2/llvm/bin/opt")).unwrap();
        assert_eq!(opt, "opt ".repeat(1000));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_zip_reaching_outside_its_folder_is_never_unpacked() {
        let dir = scratch("zip-outside");
        let (pair, public) = key();
        let top = format!("fennec-v0.4.2-{TARGET}");
        let fennec = format!("{top}/fennec");
        let script = script("0.4.2");
        for (name, mode) in [
            (format!("{top}/../evil"), 0o100_644),
            (format!("{top}/link"), 0o120_777),
            (format!("{top}\\evil"), 0o100_644),
        ] {
            let archive = stored_zip(&[(&fennec, 0o100_755, &script), (&name, mode, b"evil")]);
            let _ = std::fs::remove_dir_all(dir.join("dist"));
            release_as(&dir.join("dist"), "0.4.2", &archive, "zip", &pair);
            let launcher = launcher(&dir, &public);
            let refused = launcher.ensure("0.4.2", None).unwrap_err();
            assert!(
                refused.contains("isn't in its folder") || refused.contains("is a link"),
                "{name}: {refused}"
            );
            assert_eq!(launcher.installed(), Vec::<String>::new());
        }
        let archive = stored_zip(&[(&fennec, 0o100_755, &script)]);
        let _ = std::fs::remove_dir_all(dir.join("dist"));
        release_as(&dir.join("dist"), "0.4.2", &archive, "zip", &pair);
        launcher(&dir, &public).ensure("0.4.2", None).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
