//! An editor's session with the server, message by message, on a small kit.

use fennec_lsp::{Json, Session, uri_of};

const MAIN: &str = "from combat import Fighter, hit

## The arena's size.
SIZE = 10

def main(stdout: Stdout):
    fighter = Fighter(name=\"Kit\")
    damage = hit(fighter, 3)
    stdout.print(fighter.describe(), damage, SIZE)
";

const COMBAT: &str = "## Someone in the arena.
struct Fighter:
    name: str
    health = 100

    ## A line about this fighter.
    def describe(self) -> str:
        return f\"{self.name}: {self.health}\"

## How much a hit does,
## doubled.
def hit(
    fighter: Fighter,
    power: int,
) -> int:
    return power * 2 + fighter.health // 100
";

/// An editor talking to a session, with a kit on disk.
struct Editor {
    session: Session,
    dir: fennec_temp::Temp,
    requests: usize,
}

impl Editor {
    fn new(name: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("fennec-lsp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src"))?;
        let manifest =
            format!("name = \"demo\"\nversion = \"0.1.0\"\nfennec = \"{}\"\n", env!("CARGO_PKG_VERSION"));
        std::fs::write(dir.join("kit.toml"), manifest)?;
        std::fs::write(dir.join("src/main.fen"), MAIN)?;
        std::fs::write(dir.join("src/combat.fen"), COMBAT)?;
        let dir = fennec_temp::Temp::at(std::fs::canonicalize(dir)?);
        let mut editor = Editor { session: Session::new(), dir, requests: 0 };
        editor.request("initialize", Json::object([]));
        Ok(editor)
    }

    fn uri(&self, file: &str) -> String {
        uri_of(&self.dir.join(file))
    }

    fn request(&mut self, method: &str, params: Json) -> Json {
        self.requests += 1;
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::number(self.requests)),
            ("method", Json::string(method)),
            ("params", params),
        ]);
        let answers = self.session.handle(&message);
        let response = answers.iter().find(|answer| answer.get("id") == Some(&Json::number(self.requests)));
        response.and_then(|response| response.get("result")).cloned().unwrap_or(Json::string("no result"))
    }

    /// Why a request was refused: its error's message, or nothing when it wasn't.
    fn refusal(&mut self, method: &str, params: Json) -> String {
        self.requests += 1;
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::number(self.requests)),
            ("method", Json::string(method)),
            ("params", params),
        ]);
        let answers = self.session.handle(&message);
        let answer = answers.iter().find(|answer| answer.get("id") == Some(&Json::number(self.requests)));
        answer.and_then(|answer| answer.at(&["error", "message"])?.as_str()).unwrap_or("").to_owned()
    }

    /// Sends a notification, and gives back the diagnostics published, by file name.
    fn notify(&mut self, method: &str, params: Json) -> Vec<(String, Vec<Json>)> {
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("method", Json::string(method)),
            ("params", params),
        ]);
        by_file(&self.session.handle(&message))
    }

    fn open(&mut self, file: &str, text: &str) -> Vec<(String, Vec<Json>)> {
        let document = Json::object([
            ("uri", Json::string(self.uri(file))),
            ("languageId", Json::string("fennec")),
            ("version", Json::number(1)),
            ("text", Json::string(text)),
        ]);
        self.notify("textDocument/didOpen", Json::object([("textDocument", document)]))
    }

    fn change(&mut self, file: &str, text: &str) -> Vec<(String, Vec<Json>)> {
        let document = Json::object([("uri", Json::string(self.uri(file))), ("version", Json::number(2))]);
        let changes = Json::Array(vec![Json::object([("text", Json::string(text))])]);
        self.notify(
            "textDocument/didChange",
            Json::object([("textDocument", document), ("contentChanges", changes)]),
        )
    }

    /// A request about the place in `file` where `needle` starts, plus `into` characters.
    fn at(&mut self, method: &str, file: &str, text: &str, needle: &str, into: usize) -> Json {
        let params = Json::object([
            ("textDocument", Json::object([("uri", Json::string(self.uri(file)))])),
            ("position", position(text, needle, into)),
        ]);
        self.request(method, params)
    }
}

/// The diagnostics in what a session published, by file name.
fn by_file(published: &[Json]) -> Vec<(String, Vec<Json>)> {
    published
        .iter()
        .filter(|published| published.get("method") == Some(&Json::string("textDocument/publishDiagnostics")))
        .map(|published| {
            let uri = published.at(&["params", "uri"]).and_then(Json::as_str).unwrap_or("");
            let name = uri.rsplit('/').next().unwrap_or(uri).to_owned();
            let diagnostics =
                published.at(&["params", "diagnostics"]).and_then(Json::as_array).unwrap_or(&[]);
            (name, diagnostics.to_vec())
        })
        .collect()
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The protocol position of `needle`'s first appearance in `text`, plus `into` characters.
fn position(text: &str, needle: &str, into: usize) -> Json {
    let at = text.find(needle).map_or(0, |at| at + into);
    let before = text.get(..at).unwrap_or("");
    let line = before.matches('\n').count();
    let column = at - before.rfind('\n').map_or(0, |newline| newline + 1);
    Json::object([("line", Json::number(line)), ("character", Json::number(column))])
}

fn line_of(location: &Json) -> usize {
    location.at(&["range", "start", "line"]).and_then(Json::as_usize).unwrap_or(usize::MAX)
}

fn messages(diagnostics: &[Json]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.get("message").and_then(Json::as_str).unwrap_or("").to_owned())
        .collect()
}

/// What was published for a file, if anything was.
fn for_file<'a>(published: &'a [(String, Vec<Json>)], file: &str) -> Option<&'a [Json]> {
    published.iter().find(|(name, _)| name == file).map(|(_, diagnostics)| diagnostics.as_slice())
}

#[test]
fn diagnostics_cover_every_file_and_clear_when_fixed() {
    let mut editor = Editor::new("diagnostics").unwrap();
    let broken = MAIN.replace("damage, SIZE", "damage + True, SIZE");
    let published = editor.open("src/main.fen", &broken);
    let in_main = for_file(&published, "main.fen").unwrap();
    assert_eq!(in_main.len(), 1, "{:?}", messages(in_main));
    assert!(messages(in_main)[0].contains("can't use `+`"), "{:?}", messages(in_main));
    assert_eq!(line_of(&in_main[0]), 8);
    assert_eq!(for_file(&published, "combat.fen"), Some(&[][..]));

    let published = editor.change("src/main.fen", MAIN);
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]));
}

#[test]
fn a_format_that_doesnt_fit_is_found_before_running() {
    let mut editor = Editor::new("format_spec").unwrap();
    let published = editor.open("src/main.fen", &MAIN.replace("damage, SIZE", "f\"{damage:02x}\", SIZE"));
    let in_main = for_file(&published, "main.fen").unwrap();
    assert_eq!(in_main.len(), 1, "{:?}", messages(in_main));
    assert!(
        messages(in_main)[0].starts_with("Fennec has no format `02x`\nhelp: "),
        "{:?}",
        messages(in_main)
    );
    assert_eq!(line_of(&in_main[0]), 8);
}

#[test]
fn a_duration_with_an_unknown_unit_is_found() {
    let mut editor = Editor::new("duration_unit").unwrap();
    let published = editor.open("src/main.fen", &MAIN.replace("damage, SIZE", "5m, SIZE"));
    let in_main = for_file(&published, "main.fen").unwrap();
    assert_eq!(in_main.len(), 1, "{:?}", messages(in_main));
    let message = &messages(in_main)[0];
    assert!(message.starts_with("`5m` uses `m`, which isn't a unit of time"), "{message}");
    assert!(message.contains("minutes are `min`"), "{message}");
}

#[test]
fn a_mistake_in_an_edited_body_is_found_and_cleared() {
    let mut editor = Editor::new("edited_body").unwrap();
    editor.open("src/main.fen", MAIN);
    editor.open("src/combat.fen", COMBAT);
    let published = editor.change("src/combat.fen", &COMBAT.replace("power * 2", "power * True"));
    let in_combat = for_file(&published, "combat.fen").unwrap();
    assert_eq!(in_combat.len(), 1, "{:?}", messages(in_combat));
    assert_eq!(line_of(&in_combat[0]), 15, "a line in the edited file");
    let published = editor.change("src/combat.fen", &COMBAT.replace("power * 2", "power * 3"));
    assert_eq!(for_file(&published, "combat.fen"), Some(&[][..]));
}

#[test]
fn a_changed_signature_still_finds_what_it_breaks_in_other_files() {
    let mut editor = Editor::new("edited_signature").unwrap();
    editor.open("src/combat.fen", COMBAT);
    let published = editor.change("src/combat.fen", &COMBAT.replace("power: int,", "power: str,"));
    let in_main = messages(for_file(&published, "main.fen").unwrap());
    assert!(!in_main.is_empty(), "main.fen isn't open, but it's what broke");

    let published = editor.change("src/combat.fen", COMBAT);
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]), "and it clears when that's undone");
}

#[test]
fn asking_about_code_after_a_quick_edit_looks_at_the_whole_program() {
    let mut editor = Editor::new("after_edit").unwrap();
    editor.open("src/main.fen", MAIN);
    let edited = COMBAT.replace("power * 2", "power * 3");
    editor.open("src/combat.fen", COMBAT);
    editor.change("src/combat.fen", &edited);
    let hit = editor.at("textDocument/hover", "src/main.fen", MAIN, "hit(fighter", 0);
    let shown = hit.at(&["contents", "value"]).and_then(Json::as_str).unwrap();
    assert!(shown.contains("def hit("), "{shown}");
    let found = editor.at("textDocument/definition", "src/main.fen", MAIN, "hit(fighter", 0);
    assert!(found.to_string().contains("combat.fen"), "{found:?}");
}

#[test]
fn unsaved_text_is_checked_in_place_of_the_file() {
    let mut editor = Editor::new("unsaved").unwrap();
    editor.open("src/main.fen", MAIN);
    let published = editor.open("src/combat.fen", &COMBAT.replace("def hit(", "def strike("));
    let in_main = messages(for_file(&published, "main.fen").unwrap());
    assert!(in_main.iter().any(|message| message.contains("hit")), "{in_main:?}");
}

#[test]
fn a_diagnostics_fix_is_a_code_action() {
    let mut editor = Editor::new("fixes").unwrap();
    let text = "def double(x: int):\n    x * 2\n\ndef main(stdout: Stdout):\n    stdout.print(double(2))\n";
    editor.open("src/main.fen", text);
    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        ("range", Json::object([("start", position(text, "def", 0)), ("end", position(text, "def", 3))])),
        ("context", Json::object([("diagnostics", Json::Array(Vec::new()))])),
    ]);
    let actions = editor.request("textDocument/codeAction", params);
    let action = &actions.as_array().unwrap()[0];
    assert_eq!(action.get("kind"), Some(&Json::string("quickfix")));
    let edits =
        action.at(&["edit", "changes"]).and_then(|changes| changes.get(&editor.uri("src/main.fen"))).unwrap();
    let edit = &edits.as_array().unwrap()[0];
    assert_eq!(edit.get("newText"), Some(&Json::string(" -> int")));
    assert_eq!(edit.at(&["range", "start"]), Some(&position(text, ":\n", 0)));
}

/// The editor offers the fixes `fennec fix` makes for what the checker refuses: a local named
/// after a builtin is renamed, where it's declared and where it's read.
#[test]
fn a_local_named_after_a_builtin_has_its_rename_as_a_code_action() {
    let mut editor = Editor::new("reserved").unwrap();
    let text = "def main(stdout: Stdout):\n    len = 2\n    stdout.print(len)\n";
    editor.open("src/main.fen", text);
    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        ("range", Json::object([("start", position(text, "len =", 0)), ("end", position(text, "len =", 3))])),
        ("context", Json::object([("diagnostics", Json::Array(Vec::new()))])),
    ]);
    let actions = editor.request("textDocument/codeAction", params);
    let [action] = actions.as_array().unwrap() else { panic!("{actions:?}") };
    let edits =
        action.at(&["edit", "changes"]).and_then(|changes| changes.get(&editor.uri("src/main.fen"))).unwrap();
    let written: Vec<_> = edits.as_array().unwrap().iter().map(|edit| edit.get("newText")).collect();
    assert_eq!(written, [Some(&Json::string("count")), Some(&Json::string("count"))], "{actions:?}");
}

#[test]
fn a_fix_to_make_by_hand_is_offered_but_not_preferred() {
    let mut editor = Editor::new("by-hand").unwrap();
    let text = "def main(stdout: Stdout):\n    names = [1]\n    names = [2]\n    stdout.print(names)\n";
    let published = editor.open("src/main.fen", text);
    let shown = messages(for_file(&published, "main.fen").unwrap());
    assert!(shown.iter().any(|message| message.contains("change: declare it `mut names`")), "{shown:?}");
    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        (
            "range",
            Json::object([
                ("start", position(text, "names = [2]", 0)),
                ("end", position(text, "names = [2]", 5)),
            ]),
        ),
        ("context", Json::object([("diagnostics", Json::Array(Vec::new()))])),
    ]);
    let actions = editor.request("textDocument/codeAction", params);
    let [action] = actions.as_array().unwrap() else { panic!("{actions:?}") };
    assert_eq!(action.get("title"), Some(&Json::string("Fix by hand: declare it `mut names`")));
    assert_eq!(action.get("isPreferred"), Some(&Json::Bool(false)));
    let edits =
        action.at(&["edit", "changes"]).and_then(|changes| changes.get(&editor.uri("src/main.fen"))).unwrap();
    let edit = &edits.as_array().unwrap()[0];
    assert_eq!(edit.get("newText"), Some(&Json::string("mut ")));
    assert_eq!(edit.at(&["range", "start"]), Some(&position(text, "names", 0)));
}

/// What a published diagnostic's `code` is: a lint's rule.
fn codes(diagnostics: &[Json]) -> Vec<&str> {
    diagnostics.iter().filter_map(|diagnostic| diagnostic.get("code")?.as_str()).collect()
}

#[test]
fn lints_and_copies_show_with_their_rules_and_fixes() {
    let mut editor = Editor::new("lints").unwrap();
    let text = "def one() -> int:\n    pass\n    return 1\n\ndef main(stdout: Stdout):\n    mut items = [1]\n    \
                held = items\n    items.append(2)\n    stdout.print(len(held), len(items), one())\n";
    let published = editor.open("src/main.fen", text);
    let in_main = for_file(&published, "main.fen").unwrap();
    assert_eq!(codes(in_main), ["needless-pass", "copies"], "{:?}", messages(in_main));
    let severity = |at: usize| in_main[at].get("severity").and_then(Json::as_usize);
    assert_eq!(
        (severity(0), severity(1)),
        (Some(2), Some(4)),
        "a lint warns; a copy that runs once is a hint"
    );
    assert!(messages(in_main)[1].contains("`items` is copied here"), "{:?}", messages(in_main));

    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        ("range", Json::object([("start", position(text, "pass", 0)), ("end", position(text, "pass", 4))])),
        ("context", Json::object([("diagnostics", Json::Array(Vec::new()))])),
    ]);
    let actions = editor.request("textDocument/codeAction", params);
    let action = &actions.as_array().unwrap()[0];
    let edits =
        action.at(&["edit", "changes"]).and_then(|changes| changes.get(&editor.uri("src/main.fen"))).unwrap();
    assert_eq!(edits.as_array().unwrap()[0].get("newText"), Some(&Json::string("")));
}

/// What may copy shows in a function whose body checking writes in again, as the one with a
/// `_ = ...` is, where it was written: its place was in the copy, so it was left out.
#[test]
fn copies_show_in_a_function_that_drops_a_value() {
    let mut editor = Editor::new("copied_body").unwrap();
    let text = "def one() -> int:\n    return 1\n\ndef main(stdout: Stdout):\n    mut items = [1]\n    \
                held = items\n    items.append(2)\n    _ = one()\n    stdout.print(len(held), len(items))\n";
    let published = editor.open("src/main.fen", text);
    let in_main = for_file(&published, "main.fen").unwrap();
    assert_eq!(codes(in_main), ["copies"], "{:?}", messages(in_main));
    assert_eq!(line_of(&in_main[0]), 6);
}

/// The server's session publishes a program's mistakes as soon as the checker has found them, and
/// what the linter finds and what may copy, which take longer, once it's done: a program with a
/// mistake has nothing more to show. A code action, which may be a lint's fix, waits for them.
#[test]
fn a_staged_session_publishes_mistakes_first_then_lints_and_copies() {
    let mut editor = Editor::new("staged").unwrap();
    editor.session = Session::staged();
    let text = "def one() -> int:\n    pass\n    return 1\n\ndef main(stdout: Stdout):\n    mut items = [1]\n    \
                held = items\n    items.append(2)\n    stdout.print(len(held), len(items), one())\n";
    let published = editor.open("src/main.fen", text);
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]), "no mistakes, and the rest to come");
    assert!(editor.session.pending());
    let finished = by_file(&editor.session.finish());
    assert_eq!(codes(for_file(&finished, "main.fen").unwrap()), ["needless-pass", "copies"]);
    assert!(!editor.session.pending());
    assert!(editor.session.finish().is_empty(), "nothing is left to do");

    let broken = text.replace("return 1", "return \"one\"");
    let published = editor.change("src/main.fen", &broken);
    assert_eq!(for_file(&published, "main.fen").map(<[Json]>::len), Some(1), "{published:?}");
    assert!(!editor.session.pending(), "a program with a mistake has no lints to show");

    editor.change("src/main.fen", text);
    let saved = Json::object([("uri", Json::string(editor.uri("src/main.fen")))]);
    editor.notify("textDocument/didSave", Json::object([("textDocument", saved)]));
    assert!(editor.session.pending(), "a save checks all of the program again");
    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        ("range", Json::object([("start", position(text, "pass", 0)), ("end", position(text, "pass", 4))])),
        ("context", Json::object([("diagnostics", Json::Array(Vec::new()))])),
    ]);
    let actions = editor.request("textDocument/codeAction", params);
    let fix = actions.as_array().and_then(|actions| actions.first());
    let edits =
        fix.and_then(|fix| fix.at(&["edit", "changes"])?.get(&editor.uri("src/main.fen"))?.as_array());
    let removed = edits.and_then(|edits| edits.first()?.get("newText"));
    assert_eq!(removed, Some(&Json::string("")), "the lint's fix, which takes the `pass` out: {actions:?}");
    assert!(!editor.session.pending());
}

/// An edit that comes before the lints and costs of the program last checked are worked out, as
/// one typed straight after an open does, works them out first and then checks only what it
/// touched: the other file keeps its lint, and nothing is left to do. Checking all of the program
/// again for each edit cost the budgets' edit 4,200 million instructions, not 70 (#2247).
#[test]
fn an_edit_before_a_staged_session_finishes_finishes_first_and_checks_only_what_it_touched() {
    let mut editor = Editor::new("staged_edit").unwrap();
    editor.session = Session::staged();
    editor.open("src/combat.fen", &COMBAT.replace("    return power * 2", "    pass\n    return power * 2"));
    editor.open("src/main.fen", MAIN);
    assert!(editor.session.pending(), "the lints are still to work out");
    let published = editor.change("src/main.fen", &MAIN.replace("hit(fighter, 3)", "hit(fighter, 4)"));
    assert_eq!(codes(for_file(&published, "combat.fen").unwrap()), ["needless-pass"], "{published:?}");
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]));
    assert!(!editor.session.pending(), "the edit was checked from the finished program, quickly");
}

#[test]
fn a_quick_edit_keeps_what_other_files_show_and_lints_the_edited_one() {
    let mut editor = Editor::new("quick_lints").unwrap();
    editor.open("src/combat.fen", &COMBAT.replace("    return power * 2", "    pass\n    return power * 2"));
    editor.open("src/main.fen", MAIN);
    let published = editor.change("src/main.fen", &MAIN.replace("hit(fighter, 3)", "hit(fighter, 4)"));
    assert_eq!(codes(for_file(&published, "combat.fen").unwrap()), ["needless-pass"], "kept");
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]));
    let with_lint =
        MAIN.replace("    stdout.print(fighter", "    stdout.print(f\"go\")\n    stdout.print(fighter");
    let published = editor.change("src/main.fen", &with_lint);
    assert_eq!(codes(for_file(&published, "main.fen").unwrap()), ["plain-fstring"], "found in the edit");
    assert_eq!(codes(for_file(&published, "combat.fen").unwrap()), ["needless-pass"], "still kept");
}

/// While a file doesn't parse, as most of the time while typing, a request about another file of
/// the kit is answered from the last time all of them parsed, and so is the broken file's outline
/// (#3002). Hover, definition and the outline answered nothing anywhere in the kit.
#[test]
fn a_file_that_doesnt_parse_leaves_the_rest_of_the_kit_answered() {
    let mut editor = Editor::new("unparsed").unwrap();
    editor.open("src/combat.fen", COMBAT);
    editor.open("src/main.fen", MAIN);
    editor.change("src/main.fen", &MAIN.replace("    damage = hit(fighter, 3)\n", "    damage = \n"));
    let hover = editor.at("textDocument/hover", "src/combat.fen", COMBAT, "hit(", 1);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("nothing");
    assert!(shown.contains("def hit("), "{shown}");
    let defined = editor.at("textDocument/definition", "src/combat.fen", COMBAT, "fighter.health", 1);
    assert!(defined.as_array().is_some_and(|found| !found.is_empty()), "{defined:?}");
    let params =
        Json::object([("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))]))]);
    let outline = editor.request("textDocument/documentSymbol", params);
    let names: Vec<&str> =
        outline.as_array().unwrap_or(&[]).iter().filter_map(|symbol| symbol.get("name")?.as_str()).collect();
    assert!(names.contains(&"main"), "{outline:?}");
}

/// A bare `True` among a call's positional arguments is refused by `fennec check`, so the editor
/// marks it as an error too, with the fix that names it: after a quick edit to a body
/// and on a whole check alike (#3002). The editor never marked it, and `fennec run` refused it.
#[test]
fn a_call_fennec_check_refuses_for_its_arguments_is_an_error_in_the_editor() {
    let mut editor = Editor::new("positional").unwrap();
    let combat = format!("{COMBAT}\ndef tagged(name: str, hostile: bool) -> str:\n    return name\n");
    std::fs::write(editor.dir.join("src/combat.fen"), &combat).unwrap();
    let main = MAIN.replace("import Fighter, hit", "import Fighter, hit, tagged");
    editor.open("src/main.fen", &main);
    let swappable = main.replace("damage, SIZE)", "damage, SIZE, tagged(\"x\", True))");
    let marked = |published: &[(String, Vec<Json>)]| {
        for_file(published, "main.fen").unwrap_or(&[]).iter().any(|diagnostic| {
            diagnostic.get("severity") == Some(&Json::number(1))
                && diagnostic
                    .get("message")
                    .and_then(Json::as_str)
                    .is_some_and(|message| message.contains("name it, as `hostile=`"))
        })
    };
    let quick = editor.change("src/main.fen", &swappable);
    assert!(marked(&quick), "after a quick edit: {quick:?}");
    let mut whole = Editor::new("positional_whole").unwrap();
    std::fs::write(whole.dir.join("src/combat.fen"), &combat).unwrap();
    let opened = whole.open("src/main.fen", &swappable);
    assert!(marked(&opened), "on opening: {opened:?}");
}

#[test]
fn definitions_of_functions_locals_members_and_constants() {
    let mut editor = Editor::new("definitions").unwrap();
    editor.open("src/main.fen", MAIN);
    let combat = editor.uri("src/combat.fen");

    let hit = editor.at("textDocument/definition", "src/main.fen", MAIN, "hit(fighter", 1);
    let hit = &hit.as_array().unwrap()[0];
    assert_eq!(hit.get("uri"), Some(&Json::string(&combat)));
    assert_eq!(hit.at(&["range", "start"]), Some(&position(COMBAT, "hit(", 0)));

    let local = editor.at("textDocument/definition", "src/main.fen", MAIN, "fighter.describe", 2);
    assert_eq!(local.as_array().unwrap()[0].at(&["range", "start"]), Some(&position(MAIN, "fighter =", 0)));

    let method = editor.at("textDocument/definition", "src/main.fen", MAIN, "describe()", 3);
    assert_eq!(line_of(&method.as_array().unwrap()[0]), 6);

    let constant = editor.at("textDocument/definition", "src/main.fen", MAIN, "SIZE)", 0);
    assert_eq!(line_of(&constant.as_array().unwrap()[0]), 3);

    let in_type = editor.at("textDocument/definition", "src/combat.fen", COMBAT, "Fighter,", 1);
    assert_eq!(line_of(&in_type.as_array().unwrap()[0]), 1);

    let nothing = editor.at("textDocument/definition", "src/main.fen", MAIN, "Kit", 0);
    assert_eq!(nothing, Json::Null);
}

/// What a `with` source's cleanup uses is found where it's declared, and its calls show their
/// parameters' names, as in any block.
#[test]
fn a_sources_cleanup_has_definitions_and_hints() {
    let mut editor = Editor::new("cleanup").unwrap();
    let main = format!(
        "{MAIN}\ndef lent(fighter: Fighter) -> with int:\n    lend 1 except:\n        last = hit(fighter, 4)\n        \
         _ = last + SIZE\n"
    );
    editor.open("src/main.fen", &main);
    let local = editor.at("textDocument/definition", "src/main.fen", &main, "last + SIZE", 0);
    assert_eq!(local.as_array().unwrap()[0].at(&["range", "start"]), Some(&position(&main, "last =", 0)));
    let hints = inlays(&mut editor, "src/main.fen");
    assert!(hints.contains(&("power:".to_owned(), 12, 28)), "{hints:?}");
}

/// Names in a `with` source's `except:` block are found, and hinted, as anywhere.
#[test]
fn names_in_a_lends_except_block_are_found() {
    let mut editor = Editor::new("lend-except").unwrap();
    let main = format!(
        "{MAIN}\ndef arena(stdout: Stdout) -> with int:\n    lend SIZE except:\n        fallen = \
         Fighter(name=\"Kit\")\n        stdout.print(fallen.describe())\n"
    );
    editor.open("src/main.fen", &main);
    let local = editor.at("textDocument/definition", "src/main.fen", &main, "fallen.describe", 2);
    assert_eq!(local.as_array().unwrap()[0].at(&["range", "start"]), Some(&position(&main, "fallen =", 0)));
    let hints = inlays(&mut editor, "src/main.fen");
    let line = main.lines().position(|line| line.contains("fallen =")).unwrap();
    assert!(
        hints.iter().any(|(shown, at, column)| shown == ": Fighter" && (*at, *column) == (line, 14)),
        "{hints:?}"
    );
}

/// A name in a `{}` of an f-string across lines in `"""`s, and code after the string, are found
/// where they're written, and the string is no mistake (#294).
#[test]
fn names_in_and_after_a_string_in_triple_quotes_are_found() {
    let mut editor = Editor::new("triple").unwrap();
    let main = MAIN.replace(
        "    stdout.print(fighter.describe(), damage, SIZE)\n",
        "    report = f\"\"\"\n        {fighter.describe()}\n          took {damage}\n        \"\"\"\n    \
         stdout.print(report, SIZE)\n",
    );
    let published = editor.open("src/main.fen", &main);
    assert_eq!(messages(for_file(&published, "main.fen").unwrap_or_default()), Vec::<String>::new());
    let local = editor.at("textDocument/definition", "src/main.fen", &main, "damage}", 0);
    assert_eq!(local.as_array().unwrap()[0].at(&["range", "start"]), Some(&position(&main, "damage =", 0)));
    let constant = editor.at("textDocument/definition", "src/main.fen", &main, "SIZE)", 0);
    assert_eq!(line_of(&constant.as_array().unwrap()[0]), 3);
}

#[test]
fn members_are_found_while_the_program_has_mistakes() {
    let mut editor = Editor::new("mistakes").unwrap();
    let broken = MAIN.replace("damage, SIZE", "damage + True, SIZE");
    editor.open("src/main.fen", &broken);
    let method = editor.at("textDocument/definition", "src/main.fen", &broken, "describe()", 3);
    assert_eq!(line_of(&method.as_array().unwrap()[0]), 6);
}

#[test]
fn a_parameter_typed_by_an_interface_shows_the_interface() {
    let text = "interface Shape:\n    def area(self) -> float\n\nstruct Square:\n    def area(self) -> float:\n        return 1.0\n\n\
                def total(shape: Shape) -> float:\n    held = shape\n    return held.area()\n\n\
                def main(stdout: Stdout):\n    stdout.print(total(Square()))\n";
    let mut editor = Editor::new("interface_params").unwrap();
    editor.open("src/main.fen", text);
    let shown = |hover: &Json| hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap().to_owned();
    let total = editor.at("textDocument/hover", "src/main.fen", text, "total(Square", 0);
    assert_eq!(shown(&total), "```fennec\ndef total(shape: Shape) -> float\n```");
    let held = editor.at("textDocument/hover", "src/main.fen", text, "held.area", 0);
    assert_eq!(shown(&held), "```fennec\nheld: Shape\n```");
}

/// A value typed by an interface has the interface's methods, as a struct's value has the
/// struct's: completion after its dot offers them, and hover, definition and signature help
/// find them. That holds for a parameter written `shape: Shape` and for one of a type parameter
/// bounded by it, `T: Shape` (#3002).
#[test]
fn a_value_typed_by_an_interface_has_the_interfaces_methods() {
    let text = "interface Shape:\n    ## How much room it takes.\n    def area(self) -> float\n    def scaled(self, by: float) -> float\n\n\
                struct Square:\n    side: float\n\n    def area(self) -> float:\n        return self.side * self.side\n\n    \
                def scaled(self, by: float) -> float:\n        return self.area() * by\n\n\
                def total(shape: Shape) -> float:\n    held = shape\n    return held.area() + shape.scaled(by=2.0)\n\n\
                def first_area[T: Shape](shapes: list[T]) -> float:\n    first = shapes[0]\n    return first.area()\n\n\
                def main(stdout: Stdout):\n    stdout.print(total(Square(side=1.0)), first_area([Square(side=2.0)]))\n";
    let mut editor = Editor::new("interface_methods").unwrap();
    editor.open("src/main.fen", text);
    let shown = |hover: &Json| hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap().to_owned();
    let area = "```fennec\ndef area(self) -> float\n```\n\nHow much room it takes.";
    for (needle, into) in [("held.area", 5), ("first.area", 6)] {
        assert_eq!(
            shown(&editor.at("textDocument/hover", "src/main.fen", text, needle, into)),
            area,
            "{needle}"
        );
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, into);
        let found = found.as_array().unwrap();
        assert_eq!((found.len(), line_of(&found[0])), (1, 2), "{needle} goes to the interface's line");
    }

    let typing = text.replace("    held = shape\n", "    held = shape\n    shown = held.\n");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "held.\n", 5));
    assert_eq!(offered, ["area", "scaled"]);
    let typing = text.replace("    first = shapes[0]\n", "    first = shapes[0]\n    shown = first.\n");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "first.\n", 6));
    assert_eq!(offered, ["area", "scaled"]);

    let typing = text.replace("shape.scaled(by=2.0)", "shape.scaled(");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "scaled(\n", 7);
    assert_eq!(signatures(&help), (vec!["scaled(by: float) -> float".to_owned()], Some(0.0)));
}

#[test]
fn hovers_show_signatures_docs_and_what_names_hold() {
    let mut editor = Editor::new("hovers").unwrap();
    editor.open("src/main.fen", MAIN);
    let shown = |hover: &Json| hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap().to_owned();

    let hit = editor.at("textDocument/hover", "src/main.fen", MAIN, "hit(fighter", 0);
    assert_eq!(
        shown(&hit),
        "```fennec\ndef hit(\n    fighter: Fighter,\n    power: int,\n) -> int\n```\n\nHow much a hit does,\ndoubled."
    );
    let describe = editor.at("textDocument/hover", "src/main.fen", MAIN, "describe()", 0);
    assert_eq!(shown(&describe), "```fennec\ndef describe(self) -> str\n```\n\nA line about this fighter.");
    let fighter = editor.at("textDocument/hover", "src/main.fen", MAIN, "Fighter(name", 0);
    assert_eq!(shown(&fighter), "```fennec\nstruct Fighter\n```\n\nSomeone in the arena.");
    let damage = editor.at("textDocument/hover", "src/main.fen", MAIN, "damage, SIZE", 0);
    assert_eq!(shown(&damage), "```fennec\ndamage: int\n```");
    let field = editor.at("textDocument/hover", "src/combat.fen", COMBAT, "health = 100", 0);
    assert_eq!(shown(&field), "```fennec\nhealth = 100\n```");
    let size = editor.at("textDocument/hover", "src/main.fen", MAIN, "SIZE)", 0);
    assert_eq!(shown(&size), "```fennec\nSIZE = 10\n```\n\nThe arena's size.");
}

/// A program's type named like one of std's is known as any other: its members are offered, found
/// and shown, and its name shows as it's written. It's checked under a name of its own, `Deque'`,
/// which was shown, and nothing was found under.
#[test]
fn a_type_named_like_one_of_stds_is_the_programs_own() {
    let mut editor = Editor::new("own-deque").unwrap();
    editor.open("src/main.fen", MAIN);
    let text = "struct Deque:\n    size: int\n\n    ## One more.\n    def grown(self) -> Deque fails InvalidValue:\n        bigger = Deque(size=self.size + int.parse(\"1\")?)\n        return bigger\n\ndef main(stdout: Stdout):\n    fox = Deque(size=1).grown()?\n    stdout.print(fox.size)\n";
    editor.change("src/main.fen", text);
    let shown = |hover: &Json| hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap().to_owned();
    for (name, wanted) in [
        ("fox =", "fox: Deque"),
        ("bigger =", "bigger: Deque"),
        ("size + int", "size: int"),
        ("grown()?", "def grown(self) -> Deque fails InvalidValue"),
    ] {
        let hover = editor.at("textDocument/hover", "src/main.fen", text, name, 0);
        assert!(shown(&hover).starts_with(&format!("```fennec\n{wanted}\n```")), "{name}: {hover:?}");
    }
    let hints: Vec<String> =
        inlays(&mut editor, "src/main.fen").into_iter().map(|(label, ..)| label).collect();
    assert_eq!(hints, [": Deque", "text:", ": Deque"]);
    let typing = text.replace("fox.size)", "fox.)");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "fox.)", 4));
    assert_eq!(offered, ["size", "grown"]);
    let typing = text.replace("fox.size)", "fox.grown())");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "fox.grown(", 10);
    assert_eq!(signatures(&help).0, ["grown() -> Deque fails InvalidValue"]);
}

/// A method of std's written in Rust that std can't declare, as `Regex`'s `match`, whose name is a
/// keyword, shows the signature the checker knows. A built-in
/// type's own method shows its declaration in std, and a `Table`'s is its own, not every type's
/// of the same name. One std declares for a capability, as `Stdout`'s `print`, shows it too.
#[test]
fn hovers_on_methods_written_in_rust_show_their_signatures() {
    let mut editor = Editor::new("hovers-built-in").unwrap();
    let text = "from std.collections import Table\nfrom std.re import Regex\n\nstruct Spot:\n    x = 0\n\nstruct Counter:\n    count = 0\n\n    def add(ref self, more: int):\n        self.count += more\n\ndef main(stdout: Stdout, process: Process):\n    parts = \"a,b\".split(\",\")\n    mut spots = Table[Spot]()\n    _ = spots.add(Spot())\n    saved = process.run(\"git\", [\"status\"]) except why:\n        stdout.print(f\"couldn't run it: {why}\")\n        return\n    stdout.print(parts, saved, Regex(\"a\").match(\"a\"))\n";
    editor.open("src/main.fen", text);
    let shown = |editor: &mut Editor, needle: &str| {
        let hover = editor.at("textDocument/hover", "src/main.fen", text, needle, 1);
        hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("nothing").to_owned()
    };
    assert!(
        shown(&mut editor, "split")
            .starts_with("```fennec\ndef split(self, separator: str) -> list[str]\n```\n\nThe parts"),
        "{}",
        shown(&mut editor, "split")
    );
    assert_eq!(
        shown(&mut editor, "match(\"a"),
        "```fennec\ndef match(self, str) -> Match?\n```\n\nbuilt into `Regex`"
    );
    assert!(
        shown(&mut editor, "run(\"git").contains(") -> Output fails ProcessError\n```\n\nRuns `program`")
    );
    assert_eq!(
        shown(&mut editor, "print(parts").split("\n\n").take(2).collect::<Vec<_>>().join("\n\n"),
        "```fennec\ndef print[T](self, value: T)\n```\n\nWrites each value it's given as `str()` would, with a space between them, then a new\nline: `stdout.print(\"score:\", 42)`. It takes any number of values, of any type."
    );
    let add = shown(&mut editor, "add(Spot");
    assert_eq!(
        add,
        "```fennec\ndef add(ref self, item: T) -> Id[T]\n```\n\nAdds `item` and gives back its `Id`, which stays its own while it's there."
    );
}

/// A value named like one of std's modules, as `fs: Fs` usually is, is a value: a hover on its
/// method shows what its type declares, and going to it goes there. It was taken for the module,
/// whose functions have no `read_text_if_present`, so a hover showed nothing and going to it went
/// nowhere. A module's own function, as `json.dumps`, is still found as one.
#[test]
fn a_value_named_like_a_std_module_shows_its_types_method() {
    let mut editor = Editor::new("value-named-like-a-module").unwrap();
    let text = "from std import json\n\ndef main(stdout: Stdout, fs: Fs):\n    text = fs.read_text_if_present(\"notes.txt\") except why:\n        stdout.print(f\"couldn't read it: {why}\")\n        return\n    stdout.print(text, json.dumps(1))\n";
    editor.open("src/main.fen", text);
    let hover = editor.at("textDocument/hover", "src/main.fen", text, "read_text_if_present", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("nothing");
    assert!(
        shown.starts_with("```fennec\ndef read_text_if_present(self, path: str) -> str? fails IoError")
            && shown.contains("The text at `path`, or `None` when nothing is there"),
        "{shown}"
    );
    for (needle, file, declared) in [
        ("read_text_if_present", "/fs.fen", "    def read_text_if_present(self, path: str)"),
        ("dumps(1)", "/json.fen", "export def dumps["),
    ] {
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, 0);
        let first = found.as_array().and_then(|found| found.first());
        assert!(first.is_some(), "{needle}: {found:?}");
        let found = first.unwrap();
        let uri = found.get("uri").and_then(Json::as_str).unwrap();
        assert!(uri.ends_with(file), "{needle}: {uri}");
        let copy = std::fs::read_to_string(fennec_lsp::path_of(uri).unwrap()).unwrap();
        let line = copy.lines().nth(line_of(found)).unwrap();
        assert!(line.starts_with(declared), "{needle}: {line}");
    }
}

#[test]
fn formatting_rewrites_the_whole_document() {
    let mut editor = Editor::new("formatting").unwrap();
    let messy = "def main( stdout: Stdout ):\n  stdout.print( 1 )\n";
    editor.open("src/main.fen", messy);
    let params = Json::object([
        ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
        ("options", Json::object([("tabSize", Json::number(4)), ("insertSpaces", Json::Bool(true))])),
    ]);
    let edits = editor.request("textDocument/formatting", params.clone());
    let edit = &edits.as_array().unwrap()[0];
    assert_eq!(edit.get("newText"), Some(&Json::string("def main(stdout: Stdout):\n    stdout.print(1)\n")));
    editor.change("src/main.fen", "def main(stdout: Stdout):\n    stdout.print(1)\n");
    assert_eq!(editor.request("textDocument/formatting", params), Json::Array(Vec::new()));
}

#[test]
fn a_file_outside_a_kit_is_a_program_of_its_own() {
    let mut editor = Editor::new("single").unwrap();
    let published = editor.open("loose.fen", "def main(stdout: Stdout):\n    stdout.print(nope)\n");
    assert_eq!(published.len(), 1);
    assert!(messages(for_file(&published, "loose.fen").unwrap())[0].contains("nope"));
    let closed = editor.notify(
        "textDocument/didClose",
        Json::object([("textDocument", Json::object([("uri", Json::string(editor.uri("loose.fen")))]))]),
    );
    assert_eq!(closed, vec![("loose.fen".to_owned(), Vec::new())]);
}

#[test]
fn requests_after_shutdown_are_refused_and_exit_ends_the_session() {
    let mut session = Session::new();
    let shutdown = Json::parse(r#"{"jsonrpc":"2.0","id":1,"method":"shutdown"}"#).unwrap();
    assert_eq!(session.handle(&shutdown)[0].get("result"), Some(&Json::Null));
    let hover = Json::parse(r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{}}"#).unwrap();
    assert!(session.handle(&hover)[0].get("error").is_some());
    assert!(!session.exited());
    session.handle(&Json::parse(r#"{"jsonrpc":"2.0","method":"exit"}"#).unwrap());
    assert!(session.exited() && session.shut_down());
}

#[test]
fn names_bound_in_a_case_are_found_from_its_guard_and_body() {
    let mut editor = Editor::new("cases").unwrap();
    let text = "def size(value: int) -> str:\n    match value:\n        case 1 | 2:\n            return \"small\"\n        \
        case count if count > 9:\n            return f\"{count} is big\"\n        case _:\n            return \"medium\"\n\n\
        def main(stdout: Stdout):\n    stdout.print(size(12))\n";
    let published = editor.open("src/main.fen", text);
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]));
    let bound = position(text, "count if", 0);
    for (needle, into) in [("count > 9", 0), ("count} is", 1)] {
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, into);
        assert_eq!(found.as_array().unwrap()[0].at(&["range", "start"]), Some(&bound), "{needle}");
    }
}

/// Inside `except`, what it names and what its `case` arms bind are found, shown and offered as
/// a `match`'s are, and a program written with every form has nothing to say about it.
#[test]
fn names_under_except_are_found_shown_and_offered() {
    let mut editor = Editor::new("excepts").unwrap();
    let text = "error Bad:\n    Empty\n    Long(size: int)\n\nerror Big:\n    why: str\n\n\
        def risky(n: int) -> int fails Big:\n    if n > 5:\n        fail Big(\"big\")\n    return n\n\n\
        def act(n: int) fails Big:\n    if n == 2:\n        fail Big(\"two\")\n\n\
        def load(n: int) -> int fails Bad:\n    if n == 0:\n        fail .Empty\n    if n > 5:\n        fail .Long(size=n)\n    return n\n\n\
        def main(stdout: Stdout):\n    small = load(9) except why:\n        stdout.print(f\"{why}\")\n        0\n    \
        sized = load(9) except why:\n        case .Long(size):\n            size\n        case .Empty:\n            0\n    \
        port = risky(7) except Big(): 8080\n    \
        act(2) except failed:\n        stdout.print(failed)\n    \
        stdout.print(small + sized + port)\n";
    let published = editor.open("src/main.fen", text);
    assert_eq!(
        for_file(&published, "main.fen"),
        Some(&[][..]),
        "{:?}",
        messages(for_file(&published, "main.fen").unwrap())
    );
    let bound = position(text, "size):", 0);
    let found = editor.at("textDocument/definition", "src/main.fen", text, "size\n        case .Empty", 0);
    assert_eq!(found.as_array().unwrap()[0].at(&["range", "start"]), Some(&bound));
    let named = position(text, "why:\n        stdout", 0);
    let found = editor.at("textDocument/definition", "src/main.fen", text, "why}", 0);
    assert_eq!(found.as_array().unwrap()[0].at(&["range", "start"]), Some(&named));
    let shown =
        |hover: &Json| hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("").to_owned();
    let hover = editor.at("textDocument/hover", "src/main.fen", text, "failed)\n    stdout", 0);
    assert_eq!(shown(&hover), "```fennec\nfailed: Big\n```");
    let typing = text.replace("        stdout.print(failed)\n", "        _ = fai\n");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "fai\n", 3));
    assert_eq!(offered.first().map(String::as_str), Some("failed"), "{offered:?}");
    let keyword = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "fai\n", 0));
    assert!(keyword.iter().any(|label| label == "except"), "{keyword:?}");
}

/// Names that aren't plain uses: a named argument, a case in a pattern, a test's capability, a
/// type parameter, a comprehension's name where it's bound, and a module named in front of what
/// it holds or in its import.
#[test]
fn definitions_of_arguments_cases_capabilities_parameters_and_modules() {
    let mut editor = Editor::new("named").unwrap();
    let text = "import combat\n\nenum Shape:\n    Dot\n    Line(length: int)\n\n\
        struct Point:\n    x: int\n\n    def moved(self, by: int) -> Point:\n        return Point(x=self.x + by)\n\n\
        def scaled(value: int, times: int) -> int:\n    return value * times\n\n\
        def first[T](items: list[T]) -> T:\n    return items[0]\n\n\
        def size_of(shape: Shape) -> int:\n    match shape:\n        case .Line(length): return length\n        case .Dot: return 0\n\n\
        def main(stdout: Stdout):\n    point = Point(x=1)\n    \
        stdout.print(scaled(2, times=3), point.moved(by=2).x, size_of(.Line(length=4)), first([n for n in [1]]))\n    \
        stdout.print(combat.hit(combat.Fighter(name=\"Kit\"), 3))\n\n\
        test \"prints\"(screen: Stdout):\n    screen.print(1)\n";
    let published = editor.open("src/main.fen", text);
    let errors = for_file(&published, "main.fen").unwrap_or_default().iter();
    let errors: Vec<&Json> = errors.filter(|found| found.get("severity") == Some(&Json::number(1))).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let cases = [
        ("x=1", "x: int"),
        ("times=3", "times: int"),
        ("by=2", "by: int"),
        ("length=4", "length: int"),
        ("Line(length):", "Line(length: int)"),
        ("T:\n    return items", "T](items"),
        ("n for n", "n in [1]"),
        ("screen.print", "screen: Stdout"),
    ];
    for (needle, declared) in cases {
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, 0);
        let found = found.as_array().map(|found| &found[0]);
        assert_eq!(
            found.and_then(|found| found.at(&["range", "start"])),
            Some(&position(text, declared, 0)),
            "{needle}"
        );
    }
    let combat = Json::string(editor.uri("src/combat.fen"));
    for needle in ["combat.hit", "combat.Fighter", "combat\n\nenum"] {
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, 0);
        let found = found.as_array().map(|found| &found[0]);
        assert_eq!(found.and_then(|found| found.get("uri")), Some(&combat), "{needle}");
        assert_eq!(found.map(line_of), Some(0), "{needle}");
    }
}

/// The standard library's source is built into `fennec`, so going to what it declares goes to a
/// copy of its file, which shows in a hover too, and renaming it is refused.
#[test]
fn the_standard_librarys_declarations_are_found_in_a_copy_of_its_files() {
    let mut editor = Editor::new("library").unwrap();
    let text = "from std.math import Vec3\n\ndef main(stdout: Stdout):\n    at = Vec3(x=1.0)\n    stdout.print(at.x, at.length())\n";
    editor.open("src/main.fen", text);
    for (needle, declared) in [
        ("Vec3(x", "export struct Vec3:"),
        ("x=1.0", "    x: f32 = 0.0"),
        ("length()", "    def length(self)"),
    ] {
        let found = editor.at("textDocument/definition", "src/main.fen", text, needle, 0);
        let found = &found.as_array().unwrap()[0];
        let uri = found.get("uri").and_then(Json::as_str).unwrap();
        // The folder is named by the version and a hash of the library, so another build's never
        // writes over it.
        assert!(uri.contains(&format!("/std/{}-", env!("CARGO_PKG_VERSION"))), "{needle}: {uri}");
        assert!(uri.ends_with("/math.fen"), "{needle}: {uri}");
        let copy = std::fs::read_to_string(fennec_lsp::path_of(uri).unwrap()).unwrap();
        let line = copy.lines().nth(line_of(found)).unwrap();
        assert!(line.starts_with(declared), "{needle}: {line}");
    }
    let hover = editor.at("textDocument/hover", "src/main.fen", text, "Vec3(x", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("");
    assert!(shown.contains("struct Vec3"), "{shown}");
    let params = params_at(&editor, "src/main.fen", text, "Vec3(x", vec![("newName", Json::string("Point"))]);
    assert_eq!(editor.request("textDocument/rename", params), Json::string("no result"));
}

/// A built-in method is declared in std's files too, for its signature and its doc, so a
/// hover shows them and going to it goes to its declaration, as for a method written in Fennec.
#[test]
fn an_engine_methods_declaration_is_shown_and_found() {
    let mut editor = Editor::new("engine-methods").unwrap();
    let text =
        "def main(stdout: Stdout):\n    name = \"ana\"\n    stdout.print(name.upper(), name.split(\",\"))\n";
    editor.open("src/main.fen", text);
    let hover = editor.at("textDocument/hover", "src/main.fen", text, "upper()", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("");
    assert_eq!(
        shown,
        "```fennec\ndef upper(self) -> str\n```\n\nThe text in upper case, as Unicode has it: `\"Straße\".upper()` is `\"STRASSE\"`."
    );
    let found = editor.at("textDocument/definition", "src/main.fen", text, "split(", 0);
    let found = &found.as_array().unwrap()[0];
    let uri = found.get("uri").and_then(Json::as_str).unwrap();
    assert!(uri.ends_with("/str.fen"), "{uri}");
    let copy = std::fs::read_to_string(fennec_lsp::path_of(uri).unwrap()).unwrap();
    let line = copy.lines().nth(line_of(found)).unwrap();
    assert!(line.starts_with("    def split(self, separator: str)"), "{line}");
    // A built-in type's method is its own, not one of the same name on another type: a list's
    // `clear`, which a dict has too, saying keys.
    let cleared = "def main(stdout: Stdout):\n    mut squares = [4]\n    squares.clear()\n    stdout.print(len(squares))\n";
    editor.change("src/main.fen", cleared);
    let hover = editor.at("textDocument/hover", "src/main.fen", cleared, "clear()", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("");
    assert_eq!(shown, "```fennec\ndef clear(ref self)\n```\n\nTakes out every item.");
    // An annotation between a declaration and its doc, as a program's `@hot` is, is passed over.
    let hot = "## Twice `n`.\n@hot\ndef twice(n: int) -> int:\n    return n * 2\n\ndef main(stdout: Stdout):\n    stdout.print(twice(2))\n";
    editor.change("src/main.fen", hot);
    let hover = editor.at("textDocument/hover", "src/main.fen", hot, "twice(2)", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("");
    assert_eq!(shown, "```fennec\ndef twice(n: int) -> int\n```\n\nTwice `n`.");
}

/// A request about the place in `file` where `needle` starts, plus `into` characters, with more
/// parameters.
fn params_at(editor: &Editor, file: &str, text: &str, needle: &str, more: Vec<(&str, Json)>) -> Json {
    let mut fields = vec![
        ("textDocument".to_owned(), Json::object([("uri", Json::string(editor.uri(file)))])),
        ("position".to_owned(), position(text, needle, 0)),
    ];
    fields.extend(more.into_iter().map(|(key, value)| (key.to_owned(), value)));
    Json::Object(fields)
}

/// Each location's file name and line.
fn places(locations: &Json) -> Vec<(String, usize)> {
    let all = locations.as_array().unwrap_or(&[]);
    let place = |location: &Json| {
        let uri = location.get("uri").and_then(Json::as_str).unwrap_or("");
        (uri.rsplit('/').next().unwrap_or(uri).to_owned(), line_of(location))
    };
    let mut found: Vec<(String, usize)> = all.iter().map(place).collect();
    found.sort();
    found
}

/// An edit to a function's body is checked by itself, and what's asked about a place after it
/// is answered from that quick check: a definition in another file, a local's type, and, from
/// the whole program, every reference.
#[test]
fn after_an_edit_to_a_body_definitions_hovers_and_references_still_answer() {
    let mut editor = Editor::new("answers_after_a_body_edit").unwrap();
    editor.open("src/main.fen", MAIN);
    let edited = MAIN.replace("hit(fighter, 3)", "hit(fighter, 4)");
    let published = editor.change("src/main.fen", &edited);
    assert_eq!(for_file(&published, "main.fen"), Some(&[][..]));
    let hit = editor.at("textDocument/definition", "src/main.fen", &edited, "hit(fighter", 1);
    let hit = &hit.as_array().unwrap()[0];
    assert_eq!(hit.get("uri"), Some(&Json::string(editor.uri("src/combat.fen"))));
    assert_eq!(hit.at(&["range", "start"]), Some(&position(COMBAT, "hit(", 0)));
    let hover = editor.at("textDocument/hover", "src/main.fen", &edited, "damage =", 0);
    let shown = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("");
    assert!(shown.contains("damage: int"), "{shown}");
    let with = Json::object([("includeDeclaration", Json::Bool(true))]);
    let params = params_at(&editor, "src/main.fen", &edited, "Fighter(", vec![("context", with)]);
    assert_eq!(places(&editor.request("textDocument/references", params)).len(), 4);
}

#[test]
fn references_reach_every_file_and_can_leave_out_the_declaration() {
    let mut editor = Editor::new("references").unwrap();
    editor.open("src/main.fen", MAIN);
    let with = |include: bool| Json::object([("includeDeclaration", Json::Bool(include))]);
    let params = params_at(&editor, "src/main.fen", MAIN, "Fighter(", vec![("context", with(true))]);
    let found = editor.request("textDocument/references", params);
    assert_eq!(
        places(&found),
        [
            ("combat.fen".to_owned(), 1),
            ("combat.fen".to_owned(), 12),
            ("main.fen".to_owned(), 0),
            ("main.fen".to_owned(), 6)
        ]
    );
    let params = params_at(&editor, "src/main.fen", MAIN, "Fighter, hit", vec![("context", with(true))]);
    assert_eq!(places(&editor.request("textDocument/references", params)).len(), 4, "from the import");
    let params = params_at(&editor, "src/main.fen", MAIN, "Fighter(", vec![("context", with(false))]);
    let found = editor.request("textDocument/references", params);
    assert_eq!(places(&found).len(), 3, "without where it's declared");
    let params = params_at(&editor, "src/main.fen", MAIN, "damage =", vec![("context", with(true))]);
    let found = editor.request("textDocument/references", params);
    assert_eq!(places(&found), [("main.fen".to_owned(), 7), ("main.fen".to_owned(), 8)], "a local");
}

#[test]
fn a_rename_changes_every_use_and_refuses_what_it_cant_do_safely() {
    let mut editor = Editor::new("rename").unwrap();
    editor.open("src/main.fen", MAIN);
    let rename = |editor: &mut Editor, needle: &str, name: &str| {
        let params = params_at(editor, "src/main.fen", MAIN, needle, vec![("newName", Json::string(name))]);
        editor.request("textDocument/rename", params)
    };
    let edit = rename(&mut editor, "hit(", "strike");
    let changes = edit.get("changes").unwrap();
    let edits = |file: &str| changes.get(&editor.uri(file)).and_then(Json::as_array).map_or(0, <[Json]>::len);
    assert_eq!((edits("src/main.fen"), edits("src/combat.fen")), (2, 1));
    assert_eq!(rename(&mut editor, "hit(", "for"), Json::string("no result"), "a keyword");
    assert_eq!(rename(&mut editor, "print", "say"), Json::string("no result"), "the standard library's");
    editor.change("src/main.fen", &MAIN.replace("damage, SIZE", "damage + True, SIZE"));
    let params = params_at(&editor, "src/main.fen", MAIN, "hit(", vec![("newName", Json::string("strike"))]);
    assert_eq!(editor.request("textDocument/rename", params), Json::string("no result"), "with mistakes");
}

/// `text` with a rename's edits to it made. Its lines are ASCII, so a character is a byte.
fn applied(text: &str, edits: &[Json]) -> String {
    let offset = |place: &Json| {
        let number = |key: &str| place.get(key).and_then(Json::as_usize).unwrap_or(0);
        let line_start: usize = text.split_inclusive('\n').take(number("line")).map(str::len).sum();
        line_start + number("character")
    };
    let mut made: Vec<(usize, usize, &str)> = edits
        .iter()
        .filter_map(|edit| {
            let range = edit.get("range")?;
            Some((offset(range.get("start")?), offset(range.get("end")?), edit.get("newText")?.as_str()?))
        })
        .collect();
    made.sort_by_key(|(start, ..)| std::cmp::Reverse(*start));
    let mut changed = text.to_owned();
    for (start, end, new) in made {
        changed.replace_range(start..end, new);
    }
    changed
}

/// The program after renaming what's at `needle` to `size`, when it's renamed to one that checks,
/// and what came back otherwise.
fn renamed_to_size(editor: &mut Editor, text: &str, needle: &str) -> Result<String, String> {
    editor.change("src/main.fen", text);
    let params = params_at(editor, "src/main.fen", text, needle, vec![("newName", Json::string("size"))]);
    let edit = editor.request("textDocument/rename", params);
    let edits = edit.at(&["changes", editor.uri("src/main.fen").as_str()]).and_then(Json::as_array);
    let changed = applied(text, edits.ok_or_else(|| format!("no edit: {edit:?}"))?);
    let checks = fennec_syntax::parse(&changed)
        .is_ok_and(|module| fennec_check::check_typed_refusing(&module).is_ok());
    if checks { Ok(changed) } else { Err(format!("this doesn't check:\n{changed}")) }
}

/// A method an interface declares is renamed with the interface's and each other type's that meets
/// the interface, and one reached through a union with each of the union's types' (#3002). Each was
/// refused: renaming one type's left the others, and the interface's own line had no name to rename.
#[test]
fn a_method_an_interface_or_a_union_reaches_renames_everywhere_it_must() {
    let mut editor = Editor::new("rename-families").unwrap();
    editor.open("src/main.fen", MAIN);
    let shapes = "struct Circle:\n    radius: float\n\n    def area(self) -> float:\n        return 3.0 * self.radius * self.radius\n\nstruct Square:\n    side: float\n\n    def area(self) -> float:\n        return self.side * self.side\n\ninterface Shape:\n    def area(self) -> float\n\ndef total[T: Shape](shapes: list[T]) -> float:\n    return sum(shape.area() for shape in shapes)\n\ndef either(shape: Circle | Square) -> float:\n    return shape.area()\n\ndef main(stdout: Stdout):\n    stdout.print(total([Circle(radius=1.0)]), total([Square(side=2.0)]), either(Square(side=1.0)))\n";
    // From a type's method, the interface's line, a call through a bound, and a call on a union.
    for needle in [
        "area(self) -> float:\n        return 3.0",
        "area(self) -> float\n\ndef",
        "area() for",
        "area()\n\ndef main",
    ] {
        let changed = renamed_to_size(&mut editor, shapes, needle);
        assert!(
            changed.as_ref().is_ok_and(|changed| !changed.contains("area")),
            "from `{needle}`: {changed:?}"
        );
    }
    // A type whose methods don't meet the interface keeps its own method's name.
    let plot = "struct Circle:\n    radius: float\n\n    def area(self) -> float:\n        return 3.0 * self.radius\n\nstruct Plot:\n    acres: float\n\n    def area(self, scale: float) -> float:\n        return self.acres * scale\n\ninterface Shape:\n    def area(self) -> float\n\ndef total[T: Shape](shapes: list[T]) -> float:\n    return sum(shape.area() for shape in shapes)\n\ndef main(stdout: Stdout):\n    stdout.print(total([Circle(radius=1.0)]), Plot(acres=2.0).area(3.0))\n";
    let changed = renamed_to_size(&mut editor, plot, "area() for").unwrap();
    assert_eq!(changed.matches("area").count(), 2, "Plot's own, and its call:\n{changed}");
}

/// A name a block, a comprehension or an arrow function declares can be one the block around it has
/// too, and each is renamed on its own: the inner one's uses were taken as the outer one's, so a
/// rename left a program that checked and did something else.
#[test]
fn a_name_declared_again_inside_renames_apart_from_the_one_outside() {
    let mut editor = Editor::new("rename-inner").unwrap();
    editor.open("src/main.fen", MAIN);
    // `@` stands for the name outside, and `$` for the one inside.
    let insides = [
        "print([$ * 2 for $ in range(@) if $ != 1], @)",
        "print([[$ for $ in range(3)] for _ in range(@)], @)",
        "print({$: 2 for $ in range(3)}, @)",
        "print(sum($ + 1 for $ in range(@)), @)",
        "print(run($ => $ + 1, start=@), @)",
        "print(@)\n    for $ in range(@): stdout.print($)\n    stdout.print(@)",
        "print(@)\n    match @ + 1:\n        case $ if $ != 3: stdout.print($)\n        case _: pass\n    stdout.print(@)",
        "print(@)\n    with lent(@) as $:\n        stdout.print($)\n    stdout.print(@)",
        "print(@)\n    read = int.parse(\"4\") except $:\n        stdout.print($)\n        0\n    stdout.print(read, @)",
        "print(@)\n    def inner($: int) -> int:\n        return $ * 3\n    stdout.print(inner(@))",
    ];
    for inside in insides {
        let program = |outer: &str, inner: &str| {
            let inside = inside.replace('@', outer).replace('$', inner);
            format!(
                "def run(change: (int) -> int, start: int) -> int:\n    return change(start)\n\ndef lent(count: int) -> with int:\n    lend count\n\ndef main(stdout: Stdout):\n    {outer} = 100\n    stdout.{inside}\n"
            )
        };
        let text = program("n", "n");
        editor.change("src/main.fen", &text);
        // From where each is declared, and from the last place each is used.
        let marked = program("@", "$");
        let places = ["@", "$"].map(|name| (name, marked.find(name), marked.rfind(name)));
        let places = places.into_iter().flat_map(|(name, first, last)| [(name, first), (name, last)]);
        for (name, at) in places {
            let at = at.unwrap();
            let params = params_at(
                &editor,
                "src/main.fen",
                &marked,
                marked.get(at..).unwrap(),
                vec![("newName", Json::string("size"))],
            );
            let edit = editor.request("textDocument/rename", params);
            let edits = edit.at(&["changes", editor.uri("src/main.fen").as_str()]).and_then(Json::as_array);
            let changed = applied(&text, edits.unwrap_or_default());
            let want = if name == "@" { program("size", "n") } else { program("n", "size") };
            assert_eq!(changed, want, "from byte {at} of:\n{text}");
        }
    }
}

/// Names to rename, each with a program that `@` stands for it in.
const RENAMED: &[(&str, &str)] = &[
    (
        "Lost",
        "error @:\n    at: int\n\ndef find(id: int) -> int fails @:\n    if id > 3: fail @(at=id)\n    return id\n\ntest \"lost\":\n    assert find(9) fails @(at=9)\n\ndef main(stdout: Stdout):\n    near = find(9) except @(): 0\n    far = find(8) except why:\n        case @(at): at\n    stdout.print(near, far)\n",
    ),
    (
        "at",
        "error Lost:\n    @: int\n\ndef find(id: int) -> int fails Lost:\n    fail Lost(@=id)\n\ntest \"lost\":\n    assert find(9) fails Lost(@=9)\n\ndef main(stdout: Stdout):\n    near = find(9) except Lost(@=place): place\n    stdout.print(near)\n",
    ),
    (
        "speed",
        "enum Move:\n    Walk(@: int)\n    Run(speed: int)\n\ndef main(stdout: Stdout):\n    move: Move = .Walk(@=3)\n    match move:\n        case .Walk(@=pace) | .Run(speed=pace): stdout.print(pace)\n",
    ),
    (
        "pace",
        "enum Move:\n    Walk(speed: int)\n    Run(speed: int)\n\ndef main(stdout: Stdout):\n    move: Move = .Walk(speed=3)\n    match move:\n        case .Walk(speed=@) | .Run(speed=@): stdout.print(@)\n",
    ),
    (
        "Fox",
        "struct @:\n    age = 1\n\nstruct Owl:\n    age: int\n\nextend @:\n    def old(self) -> bool: return self.age > 3\n\ndef both(first: (@, Owl), second: (@) -> int) -> int: return second(first[0])\n\ndef named(seen: @ | Owl) -> str:\n    return match seen:\n        case @(age=1): \"young\"\n        case @(): \"fox\"\n        case Owl(): \"owl\"\n\ndef main(stdout: Stdout):\n    stdout.print(both((@(), Owl(age=2)), fox => fox.age), named(@()), @().old())\n",
    ),
    (
        "T",
        "struct Shelf[@]:\n    items: list[@]\n\n    def first(self) -> @?: return self.items[0] if len(self.items) > 0 else None\n\ndef main(stdout: Stdout):\n    stdout.print(Shelf[int](items=[1]).first())\n",
    ),
    (
        "level",
        "struct Player:\n    @: int where @ >= 1\n\ndef main(stdout: Stdout):\n    player = Player(@=2)\n    stdout.print(player.@)\n",
    ),
    (
        "seconds",
        "struct Length:\n    seconds: float\n\nstruct Moment:\n    @: float\n\n    def -(self, other: Moment) -> Length:\n        return Length(seconds=self.@ - other.@)\n\n    def -(self, length: Length) -> Moment:\n        return Moment(@=self.@ - length.seconds)\n\ndef main(stdout: Stdout):\n    stdout.print(Moment(@=3.0) - Length(seconds=1.0))\n",
    ),
    (
        "name",
        "from std import html\nfrom std.html import Html, HtmlError\n\ndef row(@: str) -> Html fails HtmlError:\n    return html.render(t\"<li>{@}</li><b>{@.upper()}</b>\")?\n\ndef main(stdout: Stdout):\n    stdout.print(row(\"fox\")?.text())\n",
    ),
    // Another enum has a case and a field of the same names.
    (
        "Red",
        "enum Light:\n    @(level: int)\n    Green\n\nenum Paint:\n    Red(level: int)\n    Blue\n\nerror Wrong:\n    Red\n\ndef lit(light: Light) -> int fails Wrong:\n    if light == .Green: fail .Red\n    return match light:\n        case .@(level=3): 3\n        case .@(level=level): level\n        case .Green: 0\n\ndef mixed(light: Light, paint: Paint) -> bool:\n    return match (light, paint):\n        case (.@(level=_), .Red(level=_)): True\n        case _: False\n\ndef main(stdout: Stdout):\n    light: Light = .@(level=3)\n    given = lit(light) except .Red: 0\n    stdout.print(given, mixed(.@(level=1), .Red(level=2)))\n",
    ),
    (
        "level",
        "enum Light:\n    Red(@: int)\n    Green\n\nenum Paint:\n    Red(level: int)\n    Blue\n\ndef mixed(light: Light, paint: Paint) -> bool:\n    return match (light, paint):\n        case (.Red(@=_), .Red(level=_)): True\n        case _: False\n\ndef main(stdout: Stdout):\n    light: Light = .Red(@=3)\n    stdout.print(mixed(light, .Red(level=2)))\n",
    ),
    (
        "health",
        "struct Fox:\n    @: int\n\n    def healed(self) -> Self: return copy(self, @=self.@ + 1)\n\n    def young() -> Self: return Self(@=3)\n\ndef main(stdout: Stdout):\n    fox = Fox.young().healed()\n    stdout.print(copy(fox, @=1), fox.@)\n",
    ),
    // Names an import gives with `as`, beside the program's own of the same names.
    (
        "blend",
        "from std.math import lerp as @\n\ndef lerp(low: float) -> float: return @(low, end=1.0, amount=0.5)\n\ndef main(stdout: Stdout):\n    stdout.print(@(0.0, end=1.0, amount=0.5), lerp(1.0))\n",
    ),
    (
        "lerp",
        "from std.math import lerp as blend\n\ndef @(low: float) -> float: return blend(low, end=1.0, amount=0.5)\n\ndef main(stdout: Stdout):\n    stdout.print(blend(0.0, end=1.0, amount=0.5), @(1.0))\n",
    ),
    (
        "data",
        "from std import json as @\nimport std.math as geometry\n\ndef main(stdout: Stdout):\n    stdout.print(@.dumps([1]), geometry.sqrt(4.0))\n",
    ),
    (
        "geometry",
        "from std import json as data\nimport std.math as @\n\ndef main(stdout: Stdout):\n    stdout.print(data.dumps([1]), @.sqrt(4.0))\n",
    ),
    // One of the standard library's types is a `Deque` too.
    (
        "size",
        "struct Deque[T]:\n    @: int\n    held: T\n\n    def grown(self) -> Deque[T]: return Deque[T](@=self.@ + 1, held=self.held)\n\ndef make() -> Deque[str]: return Deque[str](@=1, held=\"\")\n\ndef main(stdout: Stdout):\n    stdout.print(make().grown().grown().@)\n",
    ),
    (
        "score",
        "def add(@: shared int):\n    lock ref @: @ += 1\n\ndef main(stdout: Stdout):\n    shared score = 1\n    add(score)\n    lock score: stdout.print(score)\n",
    ),
];

/// A name is renamed from any place it's written, everywhere it's written: in what a function `fails`
/// with, a pattern, a type's own brackets, an `extend`, a `where` rule and a
/// `lock`. Each was missed, so the rename was refused.
#[test]
fn a_rename_reaches_every_place_a_name_can_be() {
    // In four editors at once, since each rename checks the program over.
    std::thread::scope(|scope| {
        for lot in 0..4 {
            scope.spawn(move || {
                let mut editor = Editor::new(&format!("rename-places-{lot}")).unwrap();
                editor.open("src/main.fen", MAIN);
                for (name, marked) in RENAMED.iter().skip(lot).step_by(4) {
                    renames_from_everywhere(&mut editor, name, marked).unwrap();
                }
            });
        }
    });
}

/// Renames `name`, which `@` stands for in the program `marked`, from each place it's written.
fn renames_from_everywhere(editor: &mut Editor, name: &str, marked: &str) -> Result<(), String> {
    let text = marked.replace('@', name);
    let new = if name.starts_with(char::is_uppercase) { "New" } else { "new_name" };
    let want = marked.replace('@', new);
    editor.change("src/main.fen", &text);
    for (at, _) in marked.match_indices('@') {
        let before = marked.get(..at).unwrap_or_default().replace('@', name);
        let params = Json::object([
            ("textDocument", Json::object([("uri", Json::string(editor.uri("src/main.fen")))])),
            ("position", position(&text, "", before.len())),
            ("newName", Json::string(new)),
        ]);
        let edit = editor.request("textDocument/rename", params);
        let edits = edit.at(&["changes", editor.uri("src/main.fen").as_str()]).and_then(Json::as_array);
        let edits = edits.ok_or_else(|| format!("no rename from byte {} of:\n{text}", before.len()))?;
        assert_eq!(applied(&text, edits), want, "from byte {}", before.len());
    }
    Ok(())
}

/// A rename never leaves a program that doesn't check, nor merges what it renames with something
/// else (#3002). It's checked as renamed first, so a use the lookup misses is said rather than left
/// with the old name. A new name something in the way already has is refused, as `main`'s is, and so is a case more than one enum has, which renamed by its
/// leading dot would be renamed in every enum.
#[test]
fn a_rename_that_would_break_the_program_or_merge_names_is_refused() {
    let mut editor = Editor::new("rename-safe").unwrap();
    let rename = |editor: &mut Editor, text: &str, needle: &str, name: &str| {
        editor.change("src/main.fen", text);
        let params = params_at(editor, "src/main.fen", text, needle, vec![("newName", Json::string(name))]);
        editor.refusal("textDocument/rename", params)
    };
    editor.open("src/main.fen", MAIN);
    let two = "def main(stdout: Stdout):\n    mut total = 1\n    mut count = 2\n    total += count\n    stdout.print(total, count)\n";
    let refused = rename(&mut editor, two, "count = 2", "total");
    assert!(refused.starts_with("`total` names something already, at "), "{refused}");
    assert_eq!(rename(&mut editor, two, "count = 2", "extra"), "", "a name nothing has");
    let refused = rename(&mut editor, two, "main", "start");
    assert_eq!(refused, "running the program calls `main` by its name, so it keeps it");
    let shown = "struct Fox:\n    age: int\n\n    def str(self, ref out: StrWriter):\n        out.write(\"a fox\")\n\ndef main(stdout: Stdout):\n    stdout.print(Fox(age=1))\n";
    let refused = rename(&mut editor, shown, "str(", "words");
    assert_eq!(refused, "printing a value calls `str` by its name, so it keeps it");
    let named = "from std.math import lerp as blend\n\ndef main(stdout: Stdout):\n    low = 0.0\n    stdout.print(blend(low, end=1.0, amount=0.5))\n";
    assert_eq!(rename(&mut editor, named, "blend(", "low"), "`low` names something in this file already");
    let shared = "enum Shape:\n    Point\n    Line\n\nenum Mark:\n    Point\n    Cross\n\nenum Held:\n    One(shape: Shape)\n    Two(mark: Mark)\n\ndef main(stdout: Stdout):\n    held: Held = .One(.Line)\n    given = match held:\n        case .One(.Point): 1\n        case .Two(.Cross): 2\n        case _: 3\n    stdout.print(given)\n";
    let refused = rename(&mut editor, shared, "Point): 1", "Dot");
    assert!(refused.starts_with("more than one enum has a case called `Point`"), "{refused}");
    // What the language calls by name: with the name gone, each program still checked and did
    // something else, as printing a value without its type's `str` does.
    let own = "struct Money:\n    cents: int\n\n    def str(self, ref out: StrWriter):\n        out.write(f\"${self.cents / 100}\")\n\n    def shown(self) -> str:\n        return f\"{self}\"\n\ndef main(stdout: Stdout):\n    str_of = Money(cents=250).shown()\n    stdout.print(str_of)\n";
    let refused = rename(&mut editor, own, "str(self", "text");
    assert_eq!(refused, "printing a value calls `str` by its name, so it keeps it");
    let refused = rename(&mut editor, own, "shown(self", "str");
    assert_eq!(refused, "printing a value calls `str` by its name, so nothing else takes it");
    let refused = rename(&mut editor, own, "main(stdout", "start");
    assert_eq!(refused, "running the program calls `main` by its name, so it keeps it");
    assert_eq!(rename(&mut editor, own, "shown(self", "text"), "", "a method of its own");
    let field = own.replace("cents", "message");
    assert_eq!(rename(&mut editor, &field, "message: int", "cents"), "", "a field, which nothing calls");
}

/// A name an import gives with `as` is its file's own: it leads to what it stands for, and renaming
/// it leaves that, and every other file, as it was.
#[test]
fn a_name_given_with_as_is_its_files_own() {
    let mut editor = Editor::new("given-with-as").unwrap();
    let moves = "struct Fox:\n    age: int\n\ndef step(fox: Fox) -> Fox: return Fox(age=fox.age + 1)\n";
    let main = "import combat as going\nfrom combat import Fox as Animal, step as advance\nfrom std.json import loads as read\n\ndef main(stdout: Stdout):\n    fox: Animal = advance(Animal(age=1))\n    stdout.print(going.step(fox), read[int](\"1\")?)\n";
    editor.open("src/combat.fen", moves);
    editor.open("src/main.fen", main);
    let file = editor.uri("src/main.fen");
    for (needle, shown) in [
        ("advance(", "def step("),
        ("Animal(", "struct Fox"),
        ("read[", "def loads["),
        ("read\n", "def loads["),
    ] {
        let hover = editor.at("textDocument/hover", "src/main.fen", main, needle, 0);
        let text = hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("nothing");
        assert!(text.contains(shown) && !text.contains("---"), "{needle}: {text}");
    }
    for (old, new) in [("going", "moves"), ("Animal", "Beast"), ("advance", "walk"), ("read", "parsed")] {
        let params = params_at(&editor, "src/main.fen", main, old, vec![("newName", Json::string(new))]);
        let edit = editor.request("textDocument/rename", params);
        let Some(Json::Object(changes)) = edit.get("changes") else { panic!("{old}: {edit:?}") };
        let [(renamed, edits)] = changes.as_slice() else { panic!("{old} changed {changes:?}") };
        assert_eq!(renamed, &file);
        assert_eq!(applied(main, edits.as_array().unwrap()), main.replace(old, new));
    }
    let params = params_at(&editor, "src/main.fen", main, "combat", vec![("newName", Json::string("moves"))]);
    let refused = editor.refusal("textDocument/rename", params);
    assert_eq!(refused, "`combat` is named by its file: rename the file, and what imports it");
}

#[test]
fn a_documents_outline_has_its_types_members_and_functions() {
    let mut editor = Editor::new("outline").unwrap();
    editor.open("src/combat.fen", COMBAT);
    let params =
        Json::object([("textDocument", Json::object([("uri", Json::string(editor.uri("src/combat.fen")))]))]);
    let outline = editor.request("textDocument/documentSymbol", params);
    let names = |symbols: &Json| -> Vec<String> {
        let all = symbols.as_array().unwrap_or(&[]);
        all.iter().filter_map(|symbol| symbol.get("name")?.as_str().map(str::to_owned)).collect()
    };
    assert_eq!(names(&outline), ["Fighter", "hit"]);
    let fighter = &outline.as_array().unwrap()[0];
    assert_eq!(names(fighter.get("children").unwrap()), ["name", "health", "describe"]);
}

/// The labels a completion offers, in the order it shows them.
fn labels(completion: &Json) -> Vec<String> {
    let items = completion.get("items").and_then(Json::as_array).unwrap_or(&[]);
    items.iter().filter_map(|item| item.get("label")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn completion_after_a_dot_offers_what_the_objects_type_has() {
    let mut editor = Editor::new("complete-members").unwrap();
    let typing = MAIN.replace("    damage = hit", "    shown = fighter.\n    damage = hit");
    editor.open("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "fighter.\n", 8));
    assert_eq!(offered, ["name", "health", "describe"]);
    let typing = MAIN.replace("    damage = hit", "    shown = fighter.name.st\n    damage = hit");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "name.st", 7));
    for method in ["startswith", "upper", "split", "lower"] {
        assert!(offered.contains(&method.to_owned()), "text has {method}: {offered:?}");
    }
    assert!(!offered.contains(&"health".to_owned()), "{offered:?}");
}

/// Completion after a dot finds the object's type however the line it's on is written: at the
/// start of a statement, inside code already written, in an `if` with no `:` yet, inside a call's
/// open brackets, and after a module's name. `len` isn't a method, since `x.len()` is refused.
#[test]
fn completion_after_a_dot_works_however_the_line_is_written() {
    let mut editor = Editor::new("complete-lines").unwrap();
    let typed = |line: &str| {
        MAIN.replace("    damage = hit(fighter, 3)", &format!("{line}\n    damage = hit(fighter, 3)"))
    };
    let fighter = ["name", "health", "describe"];
    for (line, cursor) in [
        ("    fighter.", "fighter.\n"),
        ("    if fighter.", "fighter.\n"),
        ("    stdout.print(fighter.", "fighter.\n"),
        ("    shown = fighter.describe()", "fighter.describe()"),
    ] {
        let text = typed(line);
        editor.change("src/main.fen", &text);
        let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &text, cursor, 8));
        assert_eq!(offered, fighter, "{line}");
    }
    let text = format!("from std import json\n\n{}", typed("    shown = json."));
    editor.change("src/main.fen", &text);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &text, "json.\n", 5));
    assert!(offered.contains(&"dumps".to_owned()) && offered.contains(&"loads".to_owned()), "{offered:?}");
    let text = typed("    shown = fighter.name.");
    editor.change("src/main.fen", &text);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &text, "name.\n", 5));
    assert!(offered.contains(&"split".to_owned()), "{offered:?}");
    assert!(!offered.contains(&"len".to_owned()), "`x.len()` is refused: {offered:?}");
}

/// What's offered at `|` in each line, and what isn't, in a program with a mistake in another function,
/// which emptied most of these. The methods the compiler has weren't offered, as `print`, nor what a
/// type of the language's reaches, an error's cases, what a failure has, or a name given with `as`,
/// and a line still being written had none of its own names.
#[test]
fn completion_offers_what_can_be_written_there() {
    const PROGRAM: &str = "from std import json as data\nfrom std.json import loads as read\nfrom std.log import Log\n\n\
        error Lost:\n    Gone(name: str)\n    Late\n\n\
        struct Unit:\n    name: str\n    hp = 10\n\n    def hurt(ref self, by: int): self.hp -= by\n\n\
        struct Door:\n    name: str\n\n    def hurt(ref self, by: int): pass\n\n    def shut(self): pass\n\n\
        def either(units: list[Unit]) -> Unit | Door:\n    return units[0]\n\n\
        def broken() -> int:\n    return \"not an int\"\n\n\
        def find(units: list[Unit], name: str) -> Unit fails Lost:\n    for unit in units:\n        \
        if unit.name == name: return unit\n    fail .Gone(name)\n\n\
        def main(stdout: Stdout, net: Net):\n    units = [Unit(name=\"ash\")]\n    LINE\n    stdout.print(units)\n\n\
        test \"it prints\"(stdout: Stdout):\n    IN_A_TEST\n    assert stdout.captured() == \"\"\n";
    let lines: [(&str, &[&str], &[&str]); 24] = [
        ("either(units).|", &["hurt"], &["name", "shut"]),
        ("@h|", &["hot", "skip", "serialize"], &["units", "hurt"]),
        ("stdout.|", &["print", "writer"], &["captured", "_given"]),
        ("shown = [unit.name for unit in units if unit.|", &["name", "hp", "hurt"], &["print"]),
        ("shown = [unit.name for unit in units if un|", &["unit", "units", "stdout"], &["hp"]),
        (
            "if units == un|",
            &["units", "Unit", "find", "str", "dict", "int", "bool"],
            &["unit", "nothing", "tuple"],
        ),
        ("while units[0].|", &["hp"], &["units"]),
        ("stdout.print(units[0].name.|", &["upper", "startswith"], &["len", "str"]),
        ("stdout.print(len(units), \"#\", un|", &["units"], &[]),
        ("parsed = int.|", &["parse"], &["abs"]),
        ("shown = data.|", &["loads", "dumps"], &["units"]),
        ("shown = re|", &["read", "data"], &["loads"]),
        ("log = Log(out=stdout, format=.|", &["Json"], &[]),
        ("_ = 1 if units == [] else fail .|", &["Gone", "Late"], &[]),
        ("shown = find(units, name=\"a\") except why: fail why.|", &["with_note", "message"], &["hp"]),
        ("shown = str(Unit(name=\"a\", h|", &["hp="], &["name="]),
        ("if str(Unit(h|", &["hp=", "name="], &[]),
        ("shown = find(units, name=\"a\")?.|", &["name", "hp", "hurt"], &["with_note"]),
        ("shown = (units[0].name + \"!\").|", &["upper"], &["hp"]),
        ("shown = net.get(\"/\")?.|", &["text", "status", "ok"], &["hp"]),
        ("shown = units.|", &["append", "sort", "pop"], &["len"]),
        ("shown = 1  # units.|", &[], &["append"]),
        ("shown = Lost.|", &["Gone", "Late"], &["hp"]),
        ("match un|", &["units"], &[]),
    ];
    let mut editor = Editor::new("complete-anywhere").unwrap();
    let mut wrong = Vec::new();
    let mut check = |marked: &str, line: &str, wanted: &[&str], unwanted: &[&str]| {
        let needle = line.replacen('|', "", 1);
        let text = marked.replacen(line, &needle, 1);
        editor.change("src/main.fen", &text);
        let into = line.find('|').unwrap();
        let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &text, &needle, into));
        let has = |name: &&&str| offered.iter().any(|label| label == **name);
        let missing: Vec<&&str> = wanted.iter().filter(|name| !has(name)).collect();
        let extra: Vec<&&str> = unwanted.iter().filter(has).collect();
        if !missing.is_empty() || !extra.is_empty() {
            wrong.push(format!("`{line}`: without {missing:?}, and with {extra:?}"));
        }
    };
    for (line, wanted, unwanted) in lines {
        let marked = PROGRAM.replace("IN_A_TEST", "pass").replace("LINE", line);
        check(&marked, line, wanted, unwanted);
    }
    // What reads a fake is offered in a test, the one place it's called.
    let marked = PROGRAM.replace("LINE", "pass").replace("IN_A_TEST", "shown = stdout.|");
    check(&marked, "shown = stdout.|", &["captured", "print"], &[]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A module of the program's own offers what it declares after its dot, by its name, its path or a
/// name given with `as`, and a call through it shows what it takes. All three offered nothing.
#[test]
fn a_module_of_the_programs_own_offers_what_it_declares() {
    let mut editor = Editor::new("own-modules").unwrap();
    for (import, name) in
        [("import combat", "combat"), ("import combat as arena", "arena"), ("import combat as c", "c")]
    {
        let start = MAIN.replace("from combat import Fighter, hit\n", &format!("{import}\n"));
        let line = format!("shown = {name}.");
        let typing = start.replace("fighter = Fighter(name=\"Kit\")", &line);
        editor.change("src/main.fen", &typing);
        let offered =
            labels(&editor.at("textDocument/completion", "src/main.fen", &typing, &line, line.len()));
        assert_eq!(offered, ["Fighter", "hit"], "{import}");
        let line = format!("{line}hit(");
        let typing = start.replace("fighter = Fighter(name=\"Kit\")", &line);
        editor.change("src/main.fen", &typing);
        let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, &line, line.len());
        assert!(signatures(&help).0.first().is_some_and(|shown| shown.starts_with("hit(")), "{import}");
    }
}

/// `serialize` and `deserialize` are hooks the compiler's own code calls, so after a dot they wait
/// until three letters of one are typed, and the editor is told to ask again until then.
#[test]
fn the_serialization_hooks_are_offered_once_three_letters_are_typed() {
    let mut editor = Editor::new("complete-hooks").unwrap();
    for (typed, hooks, more) in [
        ("", false, true),
        ("se", false, true),
        ("ser", true, false),
        ("de", false, true),
        ("st", false, false),
    ] {
        let line = format!("    shown = fighter.name.{typed}");
        let text =
            MAIN.replace("    damage = hit(fighter, 3)", &format!("{line}\n    damage = hit(fighter, 3)"));
        editor.change("src/main.fen", &text);
        let cursor = format!("name.{typed}\n");
        let completion =
            editor.at("textDocument/completion", "src/main.fen", &text, &cursor, 5 + typed.len());
        let offered = labels(&completion);
        assert_eq!(offered.contains(&"serialize".to_owned()), hooks, "after `{typed}`: {offered:?}");
        assert_eq!(completion.get("isIncomplete"), Some(&Json::Bool(more)), "after `{typed}`");
        if typed.is_empty() {
            assert!(offered.contains(&"split".to_owned()), "{offered:?}");
            assert!(!offered.contains(&"deserialize".to_owned()), "{offered:?}");
        }
    }
}

#[test]
fn completion_of_a_name_offers_whats_in_scope_first() {
    let mut editor = Editor::new("complete-names").unwrap();
    let typing = MAIN.replace("    stdout.print", "    total = da\n    stdout.print");
    editor.open("src/main.fen", &typing);
    let completion = editor.at("textDocument/completion", "src/main.fen", &typing, "= da\n", 4);
    let offered = labels(&completion);
    assert_eq!(offered.get(..3), Some(&["damage".to_owned(), "fighter".to_owned(), "stdout".to_owned()][..]));
    for name in ["SIZE", "main", "Fighter", "hit", "range", "for"] {
        assert!(offered.contains(&name.to_owned()), "{name}: {offered:?}");
    }
    assert!(!offered.contains(&"power".to_owned()), "another function's parameter: {offered:?}");
    let items = completion.get("items").and_then(Json::as_array).unwrap();
    let size = items.iter().find(|item| item.get("label") == Some(&Json::string("SIZE"))).unwrap();
    assert_eq!(size.at(&["documentation", "value"]), Some(&Json::string("The arena's size.")));
}

#[test]
fn completion_after_a_bare_dot_offers_enum_cases_and_a_type_offers_its_own() {
    let mut editor = Editor::new("complete-cases").unwrap();
    let typing = format!("{MAIN}\nenum Mood:\n    Calm\n    Angry\n\ndef mood() -> Mood:\n    .\n");
    editor.open("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "    .\n", 5));
    assert_eq!(offered.get(..2), Some(&["Calm".to_owned(), "Angry".to_owned()][..]), "{offered:?}");
    assert!(!offered.contains(&"damage".to_owned()), "{offered:?}");
    let typing = typing.replace("    .\n", "    Mood.\n");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "Mood.\n", 5));
    assert_eq!(offered, ["Calm", "Angry"]);
}

/// The labels of the signatures offered, and which parameter is marked.
fn signatures(help: &Json) -> (Vec<String>, Option<f64>) {
    let all = help.get("signatures").and_then(Json::as_array).unwrap_or(&[]);
    let labels = all.iter().filter_map(|shape| shape.get("label")?.as_str().map(str::to_owned)).collect();
    let active = match help.get("activeParameter") {
        Some(Json::Number(at)) => Some(*at),
        _ => None,
    };
    (labels, active)
}

#[test]
fn signature_help_shows_what_a_call_takes_and_marks_the_argument() {
    let mut editor = Editor::new("signature-help").unwrap();
    let typing = MAIN.replace("hit(fighter, 3)", "hit(fighter, ");
    editor.open("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "hit(fighter, ", 13);
    assert_eq!(signatures(&help), (vec!["hit(fighter: Fighter, power: int) -> int".to_owned()], Some(1.0)));
    let doc = help
        .get("signatures")
        .and_then(Json::as_array)
        .and_then(|all| all[0].at(&["documentation", "value"]));
    assert_eq!(doc, Some(&Json::string("How much a hit does,\ndoubled.")));
    let typing = MAIN.replace("hit(fighter, 3)", "hit(power=2, ");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "power=2", 6);
    assert_eq!(signatures(&help).1, Some(1.0), "a keyword argument marks the parameter it names");
    let typing = MAIN.replace("Fighter(name=\"Kit\")", "Fighter(name=\"Kit\", )");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "\", )", 3);
    assert_eq!(signatures(&help), (vec!["Fighter(name: str, health = 100)".to_owned()], Some(1.0)));
    assert_eq!(editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "damage =", 0), Json::Null);
}

/// Inside a call, completion offers the parameters no argument gives yet first, as `name=`, since
/// many calls are refused until their arguments are named; signature help reads a call with type
/// arguments, as `json.loads[Save](`, and a std module's function, as `math.sqrt(` (#3002). It
/// offered only the names in scope there, and showed nothing for either call.
#[test]
fn a_calls_unwritten_parameters_are_offered_and_its_signature_shown() {
    let mut editor = Editor::new("named-arguments").unwrap();
    let typing = MAIN.replace("hit(fighter, 3)", "hit(fighter, p");
    editor.open("src/main.fen", &typing);
    let offered =
        labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "hit(fighter, p", 14));
    assert_eq!(offered.first().map(String::as_str), Some("power="), "{offered:?}");
    assert!(!offered.iter().any(|label| label == "fighter="), "given in its place: {offered:?}");
    let named = MAIN.replace("hit(fighter, 3)", "hit(power=2, ");
    editor.change("src/main.fen", &named);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &named, "hit(power=2, ", 13));
    assert_eq!(offered.first().map(String::as_str), Some("fighter="), "{offered:?}");
    assert!(!offered.iter().any(|label| label == "power="), "named already: {offered:?}");
    let typed = MAIN
        .replace("    damage = hit(fighter, 3)\n", "    root = math.sqrt(\n    damage = hit(fighter, 3)\n")
        .replace(
            "from combat import Fighter, hit\n",
            "from combat import Fighter, hit\nfrom std import math\n",
        );
    editor.change("src/main.fen", &typed);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typed, "math.sqrt(", 10);
    assert!(signatures(&help).0.first().is_some_and(|label| label.starts_with("sqrt(")), "{help:?}");
    let loads = MAIN
        .replace(
            "    damage = hit(fighter, 3)\n",
            "    saved = json.loads[Fighter](\n    damage = hit(fighter, 3)\n",
        )
        .replace(
            "from combat import Fighter, hit\n",
            "from combat import Fighter, hit\nfrom std import json\n",
        );
    editor.change("src/main.fen", &loads);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &loads, "loads[Fighter](", 15);
    assert!(signatures(&help).0.first().is_some_and(|label| label.starts_with("loads(")), "{help:?}");
    // Its doc, above an `@intrinsic`, comes with it.
    let doc = help
        .get("signatures")
        .and_then(Json::as_array)
        .and_then(|all| all.first()?.at(&["documentation", "value"]).cloned());
    assert!(doc.is_some(), "{help:?}");
}

/// A call's parameters are offered and shown whatever it calls: a method the compiler has, as a
/// list's `sort`; a function imported `as` another name; `copy`, which takes the fields of what it
/// copies; and a builtin, only those of whose parameters that go by name are offered. The first
/// three showed nothing, and `copy` offered `field=` and `...=`.
#[test]
fn what_a_call_takes_is_shown_whatever_it_calls() {
    let start = "from std.math import lerp as blend\n\ndef lerp(text: str) -> str:\n    return text\n\nstruct Unit:\n    name: str\n    hp = 100\n\ndef main(stdout: Stdout):\n    mut units = [Unit(name=\"a\"), Unit(name=\"b\")]\n";
    let calls: [(&str, &str, &[&str]); 9] = [
        ("units.sort(", "sort(key: ((T) -> K)? = None, reverse = False)", &["key=", "reverse="]),
        (
            "units.sort(key=(unit) => unit.hp, re",
            "sort(key: ((T) -> K)? = None, reverse = False)",
            &["reverse="],
        ),
        ("parts = \"a,b\".split(", "split(separator: str) -> list[str]", &["separator="]),
        ("x = blend(0.0, ", "blend(start: float, end: float, amount: float) -> float", &["end=", "amount="]),
        ("stdout.print(copy(units[0], h", "copy(units[0], name: str, hp = 100) -> Unit", &["name=", "hp="]),
        ("unit = copy(units[0], hp=3, ", "copy(units[0], name: str, hp = 100) -> Unit", &["name="]),
        ("low = max(units, ke", "max(items, key=f) -> T", &["key="]),
        (
            "some = sorted(units, key=(unit) => unit.hp, ",
            "sorted(items, key=f, reverse=False) -> list[T]",
            &["reverse="],
        ),
        ("spots = range(3, ", "range(stop: int) -> list[int]", &[]),
    ];
    let mut editor = Editor::new("whatever-it-calls").unwrap();
    editor.open("src/main.fen", start);
    let mut wrong = Vec::new();
    for (line, signature, named) in calls {
        let typing = format!("{start}    {line}\n");
        editor.change("src/main.fen", &typing);
        let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, line, line.len());
        let shown = signatures(&help).0.into_iter().next().unwrap_or_default();
        let offered =
            labels(&editor.at("textDocument/completion", "src/main.fen", &typing, line, line.len()));
        let offered: Vec<&str> =
            offered.iter().map(String::as_str).filter(|label| label.ends_with('=')).collect();
        if shown != signature || offered != named {
            wrong.push(format!("`{line}`: {shown}, offering {offered:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A builtin function, which no file declares, is described from the checker's table (#3002):
/// its hover is each way it's called and what it does, signature help shows those ways and marks
/// the one that takes as many arguments as are written, and completion offers each, `len` among
/// them, but never one only lowering writes. They had none of it, and `len` was never offered.
#[test]
fn builtin_functions_have_hover_signature_help_and_completion() {
    let mut editor = Editor::new("builtins").unwrap();
    let text = MAIN.replace("damage, SIZE)", "sorted([damage, SIZE]), len(\"ab\"))");
    editor.open("src/main.fen", &text);
    let mut shown = |needle: &str| {
        let hover = editor.at("textDocument/hover", "src/main.fen", &text, needle, 1);
        hover.at(&["contents", "value"]).and_then(Json::as_str).unwrap_or("nothing").to_owned()
    };
    let sorted = shown("sorted(");
    assert!(
        sorted.starts_with(
            "```fennec\nsorted(items, key=f, reverse=False) -> list[T]\n```\n\nThe items in a new list"
        ),
        "{sorted}"
    );
    let len = shown("len(");
    assert!(len.starts_with("```fennec\nlen(items) -> int\n```\n\nHow many items"), "{len}");
    let typing = MAIN.replace("hit(fighter, 3)", "range(1, ");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "range(1, ", 9);
    assert_eq!(
        signatures(&help),
        (
            vec![
                "range(stop: int) -> list[int]".to_owned(),
                "range(start: int, stop: int) -> list[int]".to_owned(),
                "range(start: int, stop: int, step: int) -> list[int]".to_owned(),
            ],
            Some(1.0)
        )
    );
    assert_eq!(help.get("activeSignature"), Some(&Json::number(1)), "the way that takes two: {help:?}");
    let typing = MAIN.replace("    damage = hit", "    le\n    damage = hit");
    editor.change("src/main.fen", &typing);
    let offered = labels(&editor.at("textDocument/completion", "src/main.fen", &typing, "le\n", 2));
    assert!(offered.iter().any(|label| label == "len"), "{offered:?}");
    assert!(!offered.iter().any(|label| label == "Ok" || label == "replace"), "{offered:?}");
}

#[test]
fn signature_help_for_a_method_comes_from_the_objects_type() {
    let mut editor = Editor::new("signature-methods").unwrap();
    let typing = MAIN.replace("fighter.describe()", "fighter.name.startswith(");
    editor.open("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "startswith(", 11);
    assert_eq!(signatures(&help), (vec!["startswith(prefix: str) -> bool".to_owned()], Some(0.0)));
    let typing = MAIN.replace("fighter.describe()", "fighter.describe(");
    editor.change("src/main.fen", &typing);
    let help = editor.at("textDocument/signatureHelp", "src/main.fen", &typing, "describe(", 9);
    assert_eq!(signatures(&help).0, ["describe() -> str"]);
}

/// Each inlay hint's label, with the line and column it's at.
fn inlays(editor: &mut Editor, file: &str) -> Vec<(String, usize, usize)> {
    let params = Json::object([("textDocument", Json::object([("uri", Json::string(editor.uri(file)))]))]);
    let hints = editor.request("textDocument/inlayHint", params);
    let place =
        |hint: &Json, key: &str| hint.at(&["position", key]).and_then(Json::as_usize).unwrap_or(usize::MAX);
    let all = hints.as_array().unwrap_or(&[]);
    all.iter()
        .filter_map(|hint| {
            let label = hint.get("label")?.as_str()?.to_owned();
            Some((label, place(hint, "line"), place(hint, "character")))
        })
        .collect()
}

#[test]
fn inlay_hints_show_inferred_types_and_parameter_names() {
    let mut editor = Editor::new("inlay").unwrap();
    editor.open("src/main.fen", MAIN);
    let hints = inlays(&mut editor, "src/main.fen");
    assert!(hints.contains(&(": Fighter".to_owned(), 6, 11)), "{hints:?}");
    assert!(hints.contains(&(": int".to_owned(), 7, 10)), "{hints:?}");
    assert!(hints.contains(&("power:".to_owned(), 7, 26)), "{hints:?}");
    assert!(!hints.iter().any(|(label, ..)| label == "fighter:"), "an argument that says it: {hints:?}");
    assert!(
        !hints.iter().any(|(label, line, _)| label.starts_with(": ") && *line == 5),
        "given types: {hints:?}"
    );
}

#[test]
fn copies_in_loops_are_marked_and_none_is_a_mistake() {
    let mut editor = Editor::new("inlay-copies").unwrap();
    let once = format!(
        "{MAIN}\ndef once(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    for at in range(n):\n        \
         xs[0] = at\n    return len(snapshot) + len(xs)\n"
    );
    let published = editor.open("src/main.fen", &once);
    assert!(
        !for_file(&published, "main.fen")
            .map(messages)
            .unwrap_or_default()
            .iter()
            .any(|message| message.contains("each time")),
        "{published:?}"
    );
    let hints = inlays(&mut editor, "src/main.fen");
    assert!(hints.iter().any(|(label, line, _)| label == "copies once" && *line == 14), "{hints:?}");
    let each = format!(
        "{MAIN}\ndef each(n: int) -> int:\n    mut xs = [n]\n    mut total = 0\n    for at in range(n):\n        \
         snapshot = xs\n        xs[0] = at\n        total += len(snapshot)\n    return total\n"
    );
    let published = editor.change("src/main.fen", &each);
    let found = for_file(&published, "main.fen").unwrap();
    let mistakes: Vec<&Json> =
        found.iter().filter(|diagnostic| diagnostic.get("severity") == Some(&Json::number(1))).collect();
    // A copy each time round is a hint now: every copy is a snapshot, as the program says.
    assert!(mistakes.is_empty(), "{:?}", messages(found));
    let hints = inlays(&mut editor, "src/main.fen");
    assert!(hints.iter().any(|(label, ..)| label == "copies each pass"), "{hints:?}");
}
