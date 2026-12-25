//! Every kit in `examples/projects/` runs and prints exactly its `.out` file, and passes its
//! tests. Every kit in `examples/projects/errors/`
//! fails with exactly its `.err` file, which names the file the problem is in.

use std::fs;
use std::path::{Path, PathBuf};

fn projects_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects")
}

/// The kits in a folder, by name.
fn kits(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if let Some(name) = path.file_name().filter(|_| path.join("kit.toml").is_file()) {
            names.push(name.to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Runs a kit as `fennec run` does, from the checkout: its output, or what it said on failing.
fn run(shown_as: &str) -> Result<String, String> {
    let ran = crate::executables::fennec_command()
        .args(["run", "--no-test", shown_as])
        .current_dir(repo())
        .output()
        .map_err(|err| err.to_string())?;
    if ran.status.success() {
        Ok(String::from_utf8_lossy(&ran.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&ran.stderr).into_owned())
    }
}

/// The checkout.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn projects_print_their_expected_output() {
    if !crate::llvm::ready() {
        return;
    }
    let dir = projects_dir();
    let names = kits(&dir).unwrap();
    assert!(!names.is_empty(), "no projects found");
    for name in names {
        let shown_as = format!("examples/projects/{name}");
        let expected = fs::read_to_string(dir.join(format!("{name}.out"))).unwrap();
        let actual = run(&shown_as).unwrap_or_else(|err| panic!("{name} failed:\n{err}"));
        assert_eq!(actual, expected, "{name} printed something different");
        let tested = crate::executables::fennec_command()
            .args(["test", "--all", &shown_as])
            .current_dir(repo())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&tested.stdout);
        assert!(tested.status.success(), "{name}: {said}{}", String::from_utf8_lossy(&tested.stderr));
        assert!(!said.contains("no tests"), "{name} has no tests");
    }
}

#[test]
fn error_projects_fail_with_their_expected_message() {
    if !crate::llvm::ready() {
        return;
    }
    let dir = projects_dir().join("errors");
    let names = kits(&dir).unwrap();
    assert!(!names.is_empty(), "no error projects found");
    for name in names {
        let shown_as = format!("examples/projects/errors/{name}");
        let expected = fs::read_to_string(dir.join(format!("{name}.err"))).unwrap();
        let actual = run(&shown_as).expect_err(&format!("{name} should fail"));
        assert_eq!(actual, expected, "{name} failed with a different message");
    }
}

#[test]
fn kit_toml_takes_comments_and_an_empty_dependencies_table() {
    let text = "# my game\nname = \"arena\"  # its name\nversion = \"1.2.3\"\nfennec = \"0.0.1\"\n\n[dependencies]\n";
    let manifest = fennec_kit::Manifest::parse(text).unwrap();
    assert_eq!(
        (manifest.name.as_str(), manifest.version.as_str(), manifest.fennec.as_str()),
        ("arena", "1.2.3", "0.0.1")
    );
}

#[test]
fn kit_toml_reports_each_mistake() {
    let messages = |text: &str| -> Vec<String> {
        fennec_kit::Manifest::parse(text)
            .unwrap_err()
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    };
    let valid = "name = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n";
    assert_eq!(fennec_kit::Manifest::parse(&valid.replace("0.0.1", "dev")).unwrap().fennec, "dev");
    assert_eq!(messages(&valid.replace("0.1.0", "dev")), ["`dev` isn't a version"]);
    assert_eq!(messages(&valid.replace("arena", "Arena")), ["`Arena` can't name a kit"]);
    assert_eq!(messages(&valid.replace("arena", "star-fox")), ["`star-fox` can't name a kit"]);
    assert_eq!(messages(&valid.replace("arena", "9lives")), ["`9lives` can't name a kit"]);
    for version in ["1.0", "1.0.0.0", "+1.0.0", "1..0", "a.b.c"] {
        assert_eq!(messages(&valid.replace("0.1.0", version)), [format!("`{version}` isn't a version")]);
    }
    assert_eq!(
        messages(&valid.replace("0.1.0", "0.1#0")),
        ["`0.1#0` isn't a version"],
        "a # in a string isn't a comment"
    );
    assert_eq!(
        messages(&valid.replace("0.0.1", "99.0.0")),
        [format!("this kit needs Fennec 99.0.0, and this is Fennec {}", env!("CARGO_PKG_VERSION"))]
    );
    assert_eq!(
        messages(&valid.replace("\"arena\"", "arena")),
        ["`name` should be a string in double quotes"]
    );
    assert_eq!(messages(&format!("{valid}name = \"other\"\n")), ["`name` is set twice"]);
    assert_eq!(messages(&format!("{valid}[package]\n")), ["kit.toml has no table `[package]`"]);
    assert_eq!(messages(&format!("{valid}just words\n")), ["expected `key = \"value\"` or a `[table]`"]);
    assert_eq!(messages("fennec = \"0.0.1\"\n"), ["kit.toml needs `name`", "kit.toml needs `version`"]);
}

/// `[dependencies]` names kits from git, pinned to a commit's whole hash and maybe a folder in the
/// repository, or from a path.
#[test]
fn kit_toml_reads_dependencies_from_git_and_paths() {
    let commit = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c";
    let text = format!(
        "name = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n\n[dependencies]\nphysics = {{ git = \"https://git.example.com/studio/physics\", commit = \"{commit}\" }}\npostgres = {{ git = \"https://github.com/fennec-language/fennec\", commit = \"{commit}\", folder = \"kits/postgres\" }}  # first-party\ntools = {{ path = \"../tools\" }}\n"
    );
    let manifest = fennec_kit::Manifest::parse(&text).unwrap();
    let git = |url: &str, folder: Option<&str>| fennec_kit::Source::Git {
        url: url.to_owned(),
        commit: commit.to_owned(),
        folder: folder.map(str::to_owned),
    };
    let named = |name: &str, source| fennec_kit::Dependency { name: name.to_owned(), source };
    assert_eq!(
        manifest.dependencies,
        [
            named("physics", git("https://git.example.com/studio/physics", None)),
            named("postgres", git("https://github.com/fennec-language/fennec", Some("kits/postgres"))),
            named("tools", fennec_kit::Source::Path("../tools".to_owned())),
        ]
    );
}

#[test]
fn kit_toml_says_what_is_wrong_with_a_dependency() {
    let message = |line: &str| -> String {
        let text =
            format!("name = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n[dependencies]\n{line}\n");
        let errors = fennec_kit::Manifest::parse(&text).unwrap_err();
        assert_eq!(errors.len(), 1, "{line}");
        errors.into_iter().next().map(|error| error.message).unwrap_or_default()
    };
    let commit = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c";
    let url = "https://git.example.com/physics";
    for pinned in ["main", "v1.2.0", "3f9c2a1", "3F9C2A1E7B4D3F9C2A1E7B4D3F9C2A1E7B4D3F9C"] {
        assert_eq!(
            message(&format!("physics = {{ git = \"{url}\", commit = \"{pinned}\" }}")),
            format!("`{pinned}` isn't a commit's whole hash")
        );
    }
    assert_eq!(
        message(&format!("physics = {{ git = \"{url}\" }}")),
        "`physics` needs the `commit` it's pinned to"
    );
    for address in ["--upload-pack=touch /tmp/x", "ext::sh -c touch% /tmp/x"] {
        assert_eq!(
            message(&format!("physics = {{ git = \"{address}\", commit = \"{commit}\" }}")),
            format!("`{address}` isn't a git repository's address")
        );
    }
    assert_eq!(
        message(&format!("physics = {{ git = \"{url}\", commit = \"{commit}\", folder = \"../up\" }}")),
        "`../up` isn't a folder inside the repository"
    );
    assert_eq!(message("tools = { path = \"../tools\", git = \"x\" }"), "`tools` has both `git` and `path`");
    assert_eq!(message("tools = { place = \"../tools\" }"), "a dependency has no key called `place`");
    assert_eq!(message("fennec = \"0.4.2\""), "the Fennec a kit builds with isn't a dependency");
    assert_eq!(message("tools = { path = \"../tools\" "), "`tools`'s braces don't close on its line");
    assert_eq!(message("tools = 5"), "`tools` should be a table in braces");
    assert_eq!(
        message("lasers = \"1.0.0\""),
        "`lasers` asks for a version from the Den, which isn't built yet"
    );
    assert_eq!(message("Tools = { path = \"../tools\" }"), "`Tools` can't name a kit");
    assert_eq!(
        message("tools = { path = \"../tools\" }\ntools = { path = \"../other\" }"),
        "`tools` is listed twice"
    );
}

/// What kit.toml with `tail` after its own keys is told, each message with its help: nothing, if it
/// reads.
fn told(tail: &str) -> Vec<(String, String)> {
    let text = format!("name = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n{tail}");
    let errors = fennec_kit::Manifest::parse(&text).err().unwrap_or_default();
    errors.into_iter().map(|error| (error.message, error.help.unwrap_or_default())).collect()
}

/// The one message kit.toml with `tail` after its own keys is told, with its help.
fn told_once(tail: &str) -> (String, String) {
    let found = told(tail);
    assert_eq!(found.len(), 1, "{tail}: {found:?}");
    found.into_iter().next().unwrap_or_default()
}

/// A line in the wrong place in kit.toml is told where it goes, not that it asks the Den for a
/// version: one of kit.toml's own keys below `[dependencies]`, where anything added at the end of
/// the file lands; a dependency broken over lines, once, with its other lines let be; and a
/// dependency's key on a line of its own.
/// A `tag`, `branch`, `rev` or `version`, as Cargo and Go pin one, is told a dependency is pinned
/// to a commit, and how to find it (#3004).
#[test]
fn kit_toml_says_where_a_line_in_the_wrong_place_goes() {
    let commit = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c";
    let url = "https://git.example.com/physics";
    for key in ["name", "version"] {
        let (message, help) = told_once(&format!("[dependencies]\n{key} = \"0.2.0\"\n"));
        assert_eq!(
            message,
            format!("`{key}` is one of kit.toml's own keys, so it goes above `[dependencies]`")
        );
        assert!(help.contains("move this one up"), "{help}");
    }
    let broken = [
        format!("http = {{\n    git = \"{url}\",\n    commit = \"{commit}\"\n}}\n"),
        format!("http = {{ git = \"{url}\",\n    commit = \"{commit}\" }}\n"),
        format!("http = {{ git = \"{url}\",\n    commit = \"{commit}\",\n}}\n"),
    ];
    for lines in &broken {
        let (message, help) = told_once(&format!("[dependencies]\n{lines}"));
        assert_eq!(message, "`http`'s braces don't close on its line", "{lines}");
        assert!(help.starts_with("a dependency is written on one line, however long"), "{help}");
    }
    // The lines after one broken over several are read again once it ends.
    let after = told(&format!("[dependencies]\n{}lasers = \"1.0.0\"\n", broken[0]));
    let messages: Vec<&str> = after.iter().map(|(message, _)| message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "`http`'s braces don't close on its line",
            "`lasers` asks for a version from the Den, which isn't built yet"
        ]
    );
    assert_eq!(told_once("[features]\n").1, "the only table so far is `[dependencies]`");
    let (message, help) = told_once(&format!("[dependencies]\ngit = \"{url}\"\n"));
    assert_eq!(message, "`git` goes inside a dependency's braces, on the dependency's own line");
    assert!(help.starts_with("a dependency is written on one line"), "{help}");
    let pinned = |key: &str, given: &str| {
        told_once(&format!("[dependencies]\nphysics = {{ git = \"{url}\", {key} = \"{given}\" }}\n"))
    };
    let (message, help) = pinned("tag", "v1.0");
    assert_eq!(message, "a dependency is pinned to a commit, not a `tag`, which can move");
    assert!(help.starts_with(&format!("`git ls-remote {url} v1.0` gives the commit it names now")), "{help}");
    let (message, help) = pinned("branch", "main");
    assert_eq!(message, "a dependency is pinned to a commit, not a `branch`, which can move");
    assert!(help.starts_with(&format!("`git ls-remote {url} main`")), "{help}");
    let (message, help) = pinned("rev", "3f9c2a1");
    assert_eq!(message, "a dependency's commit is written `commit`, not `rev`");
    assert!(help.contains("`git rev-parse 3f9c2a1`"), "{help}");
    let (message, help) = pinned("version", "1.0.0");
    assert_eq!(message, "a dependency is pinned to a commit, not a `version`");
    assert!(help.starts_with(&format!("`git ls-remote --tags {url}` lists the kit's tags")), "{help}");
}

/// A `[dependencies.http]` table, as Cargo writes one, is told once, saying to write the dependency
/// on one line under `[dependencies]`, with every line up to the next table let be: Cargo's
/// `version` and `tag`, an array over lines, and a dependency TOML reads as the table's key (#3004).
#[test]
fn kit_toml_tells_a_cargo_table_once() {
    let commit = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c";
    let url = "https://git.example.com/physics";
    let (message, help) =
        told_once(&format!("[dependencies.http]\ngit = \"{url}\"\ncommit = \"{commit}\"\n"));
    assert_eq!(message, "kit.toml has no table `[dependencies.http]`");
    assert!(
        help.starts_with("a dependency is written on one line under `[dependencies]`: `http = {"),
        "{help}"
    );
    // Whatever Cargo writes in the table is let be: the table's one message says what to do.
    for lines in [
        "version = \"1.0\"\n".to_owned(),
        format!("git = \"{url}\"\ntag = \"v1.0\"\nfeatures = [\n    \"tls\",\n]\n"),
        format!("git = \"{url}\"\ncommit = \"{commit}\"\n\nlasers = {{ path = \"../lasers\" }}\n"),
    ] {
        let (message, _) = told_once(&format!("[dependencies.http]\n{lines}"));
        assert_eq!(message, "kit.toml has no table `[dependencies.http]`", "{lines}");
    }
    // Each table is told once, and a line after `[dependencies]` is read again.
    let tables = told(
        "[dependencies.http]\nversion = \"1.0\"\n[dependencies.json]\nversion = \"2.0\"\n[dependencies]\nlasers = \"1.0.0\"\n",
    );
    let messages: Vec<&str> = tables.iter().map(|(message, _)| message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "kit.toml has no table `[dependencies.http]`",
            "kit.toml has no table `[dependencies.json]`",
            "`lasers` asks for a version from the Den, which isn't built yet"
        ]
    );
}

/// A table kit.toml hasn't got is told once, with where its lines go, and they aren't told again as
/// keys of the kit's own. `[kit]`'s and `[package]`'s are the kit's, so they're read, and those of
/// `[dependency]` are read as `[dependencies]`.
#[test]
fn kit_toml_says_where_another_tables_lines_go() {
    let top = "take the line out: `name`, `version` and `fennec` go at the top of kit.toml, in no table";
    let listed = "a kit's dependencies all go under `[dependencies]`";
    for (table, lines, help) in [
        ("package", "", top),
        ("dependency", "lasers = { path = \"../lasers\" }\n", listed),
        ("dev-dependencies", "lasers = { path = \"../lasers\" }\n", listed),
        ("tool.lint", "width = 100\nstrict = true\n", "the only table so far is `[dependencies]`"),
    ] {
        let told = told_once(&format!("[{table}]\n{lines}"));
        assert_eq!(told, (format!("kit.toml has no table `[{table}]`"), help.to_owned()));
    }
    let kit = "[kit]\nname = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n";
    let told: Vec<String> =
        fennec_kit::Manifest::parse(kit).unwrap_err().into_iter().map(|told| told.message).collect();
    assert_eq!(told, ["kit.toml has no table `[kit]`"]);
}

/// What a dependency is handed isn't written in kit.toml: the compiler works it out, and
/// `fennec update` records it in kit.lock. A `gets` on a dependency's line is refused, saying so,
/// with no fix.
#[test]
fn kit_toml_has_no_gets_as_capabilities_are_worked_out() {
    for line in [
        "http = { path = \"../http\", gets = [\"Net\"] }",
        "http = { gets = [], path = \"../http\" }",
        "http = { path = \"../http\", gets = \"Net\" }",
    ] {
        let text =
            format!("name = \"arena\"\nversion = \"0.1.0\"\nfennec = \"0.0.1\"\n[dependencies]\n{line}\n");
        let errors = fennec_kit::Manifest::parse(&text).unwrap_err();
        assert_eq!(errors.len(), 1, "{line}");
        assert_eq!(errors[0].message, "`http`'s capabilities aren't written in kit.toml", "{line}");
        assert!(errors[0].fixes.is_empty() && errors[0].hint.is_none(), "{line}");
        let help = errors[0].help.clone().unwrap_or_default();
        assert!(help.contains("`fennec update` shows it and records it in kit.lock"), "{help}");
    }
}

#[test]
fn kit_toml_errors_point_at_their_line() {
    let text = "name = \"arena\"\n  colour = \"red\"  # indented\n";
    let errors = fennec_kit::Manifest::parse(text).unwrap_err();
    let start = text.find("colour").unwrap();
    let end = text.find("  #").unwrap();
    assert_eq!(errors.first().map(|error| error.span), Some(fennec_syntax::Span::new(start, end)));
}
