//! One editor's session: the documents it has open, and the answer to each message.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fennec_kit::Overlay;
use fennec_syntax::Span;

use crate::aliases::{alias_at, alias_places, alias_taken};
use crate::analysis::{Analysis, Clean, analyze, edited_bodies, program_of};
use crate::completion;
use crate::declaration::{declarations, hover_text};
use crate::definition::{Target, target};
use crate::inlay;
use crate::json::Json;
use crate::references::{
    called_by_name, enums_with_case, import_at, own, references, renamed, taken, valid_name,
};
use crate::signature;
use crate::symbols::outline;
use crate::text;

/// The protocol's error codes.
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_REQUEST: i32 = -32600;
/// A request that could be answered but wasn't, like a rename that isn't safe.
const REQUEST_FAILED: i32 = -32803;
/// A request the editor called off before it was answered.
const REQUEST_CANCELLED: i32 = -32800;

/// What a session keeps between messages.
#[derive(Default)]
pub struct Session {
    /// Each open document's text, by URI.
    documents: BTreeMap<String, String>,
    /// How many times a document has changed, so a cached analysis knows it's out of date.
    changes: u64,
    /// The last program analyzed, with the change count it saw.
    cached: Option<(PathBuf, u64, Analysis)>,
    /// The last analysis of a program whose files all parsed, kept while one since doesn't: a
    /// definition, a hover, references and inlay hints in a file as it was then are answered from
    /// it, and so is the outline of any of its files (#3002). While a file doesn't parse, as most
    /// of the time while typing, they answered nothing, in every file of the kit.
    parsed: Option<(PathBuf, Analysis)>,
    /// The last program with no mistakes, to tell what an edit since can have changed.
    clean: Option<Clean>,
    /// The URIs each program last published diagnostics for, to clear them when they're gone.
    published: BTreeMap<PathBuf, BTreeSet<String>>,
    /// Whether a program's lints and costs wait for `finish`, after its mistakes are published.
    staged: bool,
    /// The document whose program's lints and costs are still to be published, by its URI and
    /// path, with the program.
    unfinished: Option<(String, PathBuf, PathBuf)>,
    shut_down: bool,
    exited: bool,
}

impl Session {
    /// A session that answers each message in full: what it publishes for a program with no
    /// mistakes holds what the linter finds and what may copy too.
    pub fn new() -> Self {
        Session::default()
    }

    /// A session that publishes a program's mistakes as soon as the checker has found them, and
    /// leaves what the linter finds and what may copy, which take longer, to `finish`, as the
    /// server runs it. On a program of 200,000 lines, that's the difference between about 6
    /// seconds and about 20 before an editor shows anything.
    pub fn staged() -> Self {
        Session { staged: true, ..Session::default() }
    }

    /// Whether the program last checked still has its lints and costs to work out.
    pub fn pending(&self) -> bool {
        self.cached.as_ref().is_some_and(|(_, _, analysis)| analysis.pending)
    }

    /// Works out what the linter finds and what may copy in the program last checked, when that's
    /// still to do, and publishes them with its diagnostics again.
    pub fn finish(&mut self) -> Vec<Json> {
        let unfinished = self.unfinished.take();
        let Some((program, _, analysis)) = self.cached.as_mut() else { return Vec::new() };
        if !analysis.pending {
            return Vec::new();
        }
        analysis.finish(program.is_dir());
        if let Some(clean) = Clean::of(program, analysis) {
            self.clean = Some(clean);
        }
        let program = program.clone();
        match unfinished {
            Some((uri, file, of)) if of == program => self.publish(&uri, &file, program),
            _ => Vec::new(),
        }
    }

    /// Whether the editor has said it's done: the session ends after this.
    pub fn exited(&self) -> bool {
        self.exited
    }

    /// Whether the editor asked to shut down before it said it was done, as it should.
    pub fn shut_down(&self) -> bool {
        self.shut_down
    }

    /// The answer to one message: a response if it's a request, and any notifications, like
    /// new diagnostics after a change.
    pub fn handle(&mut self, message: &Json) -> Vec<Json> {
        let method = message.get("method").and_then(Json::as_str).unwrap_or("");
        // A code action may be a lint's fix, and an inlay hint may be a copy, so these wait for
        // lints and costs, as does `fennec/settled`, which is answered once everything is.
        let mut answers = match method {
            "textDocument/codeAction" | "textDocument/inlayHint" | "fennec/settled" => self.finish(),
            _ => Vec::new(),
        };
        answers.extend(self.answer(message, method));
        answers
    }

    fn answer(&mut self, message: &Json, method: &str) -> Vec<Json> {
        let params = message.get("params").unwrap_or(&Json::Null);
        let Some(id) = message.get("id").cloned() else {
            return self.notification(method, params);
        };
        if self.shut_down {
            return vec![error(id, INVALID_REQUEST, "the server has shut down")];
        }
        let result = match method {
            "initialize" => Some(capabilities()),
            // Answered once everything the last change asked for is published, so whatever
            // sends it knows the server has finished, as the budgets time it.
            "fennec/settled" => Some(Json::Null),
            "shutdown" => {
                self.shut_down = true;
                Some(Json::Null)
            }
            "textDocument/definition" => Some(self.definition(params)),
            "textDocument/hover" => Some(self.hover(params)),
            "textDocument/codeAction" => Some(self.code_actions(params)),
            "textDocument/formatting" => Some(self.formatting(params)),
            "textDocument/references" => Some(self.references(params)),
            "textDocument/documentSymbol" => Some(self.symbols(params)),
            "textDocument/completion" => Some(self.completion(params)),
            "textDocument/signatureHelp" => Some(self.signature_help(params)),
            "textDocument/inlayHint" => Some(self.inlay_hints(params)),
            "textDocument/rename" => match self.rename(params) {
                Ok(edit) => Some(edit),
                Err(message) => return vec![error(id, REQUEST_FAILED, &message)],
            },
            _ => None,
        };
        match result {
            Some(result) => {
                vec![Json::object([("jsonrpc", Json::string("2.0")), ("id", id), ("result", result)])]
            }
            None => vec![error(id, METHOD_NOT_FOUND, &format!("Fennec doesn't answer `{method}`"))],
        }
    }

    fn notification(&mut self, method: &str, params: &Json) -> Vec<Json> {
        let uri = params.at(&["textDocument", "uri"]).and_then(Json::as_str).unwrap_or("").to_owned();
        match method {
            "exit" => {
                self.exited = true;
                Vec::new()
            }
            "textDocument/didOpen" => {
                let text = params.at(&["textDocument", "text"]).and_then(Json::as_str).unwrap_or("");
                self.documents.insert(uri.clone(), text.to_owned());
                self.changed(&uri)
            }
            "textDocument/didChange" => {
                // Documents are synced whole, so the last change holds all of the text.
                let changes = params.get("contentChanges").and_then(Json::as_array).unwrap_or(&[]);
                let Some(text) = changes.last().and_then(|change| change.get("text")).and_then(Json::as_str)
                else {
                    return Vec::new();
                };
                self.documents.insert(uri.clone(), text.to_owned());
                self.edited(&uri)
            }
            "textDocument/didSave" => self.changed(&uri),
            "textDocument/didClose" => {
                self.documents.remove(&uri);
                self.changed(&uri)
            }
            _ => Vec::new(),
        }
    }

    /// What an edit to a document means: only as much checking as it can need.
    fn edited(&mut self, uri: &str) -> Vec<Json> {
        self.changes += 1;
        let Some(file) = text::path_of(uri).map(|path| canonical(&path)) else { return Vec::new() };
        let program = program_of(&file);
        // The lints and costs of the program last checked, when they're still to work out, come
        // first: an edit's quick check starts from them. Left to the server's idle moments, an
        // editor typing right after an open or a save never left one, so each edit checked all of
        // the program again. What finishing publishes, this edit publishes again just after.
        if self.pending() && self.cached.as_ref().is_some_and(|(cached, ..)| *cached == program) {
            let _ = self.finish();
        }
        let quick = self.clean.as_ref().and_then(|clean| edited_bodies(clean, &program, &self.overlay()));
        match quick {
            Some(analysis) => self.cache(program.clone(), analysis),
            None => self.refresh(&program),
        }
        self.publish_checked(uri, &file, program)
    }

    /// Checks again the program a changed document belongs to, and publishes what it finds.
    fn changed(&mut self, uri: &str) -> Vec<Json> {
        self.changes += 1;
        let Some(file) = text::path_of(uri).map(|path| canonical(&path)) else { return Vec::new() };
        let program = program_of(&file);
        self.refresh(&program);
        self.publish_checked(uri, &file, program)
    }

    /// Publishes what the checker found, and keeps what's needed to publish again once the
    /// lints and costs are worked out, when they wait for `finish`.
    fn publish_checked(&mut self, uri: &str, file: &Path, program: PathBuf) -> Vec<Json> {
        self.unfinished = self.pending().then(|| (uri.to_owned(), file.to_path_buf(), program.clone()));
        self.publish(uri, file, program)
    }

    /// Publishes what's in each file of the analysis. A file that no longer has anything gets an
    /// empty list, which clears it.
    fn publish(&mut self, uri: &str, file: &Path, program: PathBuf) -> Vec<Json> {
        let Some((_, _, analysis)) = &self.cached else { return Vec::new() };
        let uri_of = |path: &str| self.uri_of(path);
        let mut lists = analysis.diagnostics_by_file(&text::shown(file), &uri_of);
        // A single file that's closed is no one's concern anymore.
        if program == *file && !self.documents.contains_key(uri) {
            lists = vec![(text::shown(file), Vec::new())];
        }
        let mut published = BTreeSet::new();
        let mut notifications = Vec::new();
        for (path, diagnostics) in lists {
            let uri = self.uri_of(&path);
            if !diagnostics.is_empty() {
                published.insert(uri.clone());
            }
            notifications.push(publish(&uri, diagnostics));
        }
        let before = self.published.insert(program, published.clone()).unwrap_or_default();
        let gone =
            before.difference(&published).filter(|uri| !notifications.iter().any(|sent| sent_to(sent, uri)));
        notifications.extend(gone.map(|uri| publish(uri, Vec::new())).collect::<Vec<_>>());
        notifications
    }

    /// Analyzes a program, unless it's analyzed already and no document has changed since.
    fn refresh(&mut self, program: &Path) {
        let fresh = matches!(
            &self.cached,
            Some((cached, changes, analysis))
                if cached == program && *changes == self.changes && !analysis.partial
        );
        if !fresh {
            let mut analysis = analyze(program, &self.overlay());
            if !self.staged {
                analysis.finish(program.is_dir());
            }
            if let Some(clean) = Clean::of(program, &analysis) {
                self.clean = Some(clean);
            }
            self.cache(program.to_path_buf(), analysis);
        }
    }

    /// Keeps `analysis` as the program's last, and the one before it as the last that parsed,
    /// when this one doesn't parse and that one did.
    fn cache(&mut self, program: PathBuf, analysis: Analysis) {
        if analysis.module.is_some() {
            self.parsed = None;
        } else if let Some((before, _, old)) = self.cached.take()
            && before == program
            && old.module.is_some()
        {
            self.parsed = Some((before, old));
        }
        self.cached = Some((program, self.changes, analysis));
    }

    /// What to answer a request that only reads about `file` from: what `analysis_of` gives, or
    /// all of the program for one about all of it. While that has no module, since a file doesn't
    /// parse, it's the last analysis that parsed, when it has `file` as it is now, or for the
    /// file's outline, at all. A request that changes code, a rename or a fix, never is.
    fn answering(&mut self, file: &Path, whole: bool, outline: bool) -> Option<&Analysis> {
        let program = program_of(file);
        let parses = if whole { self.analysis(&program)? } else { self.analysis_of(file)? }.module.is_some();
        if !parses && self.parsed_has(file, &program, outline) {
            return self.parsed.as_ref().map(|(_, analysis)| analysis);
        }
        if whole { self.analysis(&program) } else { self.analysis_of(file) }
    }

    /// Whether the last analysis that parsed is of `program` and has `file`, as it is now unless
    /// `any_text`.
    fn parsed_has(&self, file: &Path, program: &Path, any_text: bool) -> bool {
        let Some((parsed, analysis)) = &self.parsed else { return false };
        let Some((then, _)) = analysis.sources.by_path(&text::shown(file)) else { return false };
        parsed == program && (any_text || self.text_now(file).as_deref() == Some(then))
    }

    /// A file's text now: the open document's, or else what's on disk.
    fn text_now(&self, file: &Path) -> Option<String> {
        let uri = self.uri_of(&text::shown(file));
        self.documents.get(&uri).cloned().or_else(|| std::fs::read_to_string(file).ok())
    }

    /// What to answer a request about a place in `file` from: the quick analysis an edit left,
    /// when it has the file, or else the whole program's. After an edit, that's the files it touched
    /// and what they import, so a definition or a hover there doesn't wait for all of a big kit to be
    /// checked again. Its types are worked out the first time they're needed (`Analysis::types`).
    fn analysis_of(&mut self, file: &Path) -> Option<&Analysis> {
        let program = program_of(file);
        let path = text::shown(file);
        let quick = matches!(
            &self.cached,
            Some((cached, changes, analysis))
                if *cached == program && *changes == self.changes && analysis.partial
                    && analysis.module.is_some() && analysis.sources.by_path(&path).is_some()
        );
        if !quick {
            return self.analysis(&program);
        }
        self.cached.as_ref().map(|(_, _, analysis)| analysis)
    }

    /// The analysis of a program, made fresh if it isn't.
    fn analysis(&mut self, program: &Path) -> Option<&Analysis> {
        self.refresh(program);
        self.cached.as_ref().map(|(_, _, analysis)| analysis)
    }

    /// The open documents' text, by the paths loading reads them from.
    fn overlay(&self) -> Overlay {
        self.documents
            .iter()
            .filter_map(|(uri, text)| Some((canonical(&text::path_of(uri)?), text.clone())))
            .collect()
    }

    /// The URI of a path: the open document's own when one is open there, since an editor
    /// may name a file by a path with links in it.
    fn uri_of(&self, path: &str) -> String {
        uri_among(&self.documents, path)
    }

    /// What a request's position refers to, with the analysis of its document's program: all of
    /// it when the request is about the `whole` program, as finding references is. A request that
    /// only `reads` may be answered from the last analysis that parsed (`answering`).
    fn at_position(&mut self, params: &Json, whole: bool, reads: bool) -> Option<(Target, &Analysis)> {
        let uri = params.at(&["textDocument", "uri"])?.as_str()?;
        let file = canonical(&text::path_of(uri)?);
        let path = text::shown(&file);
        let analysis = if reads {
            self.answering(&file, whole, false)?
        } else if whole {
            self.analysis(&program_of(&file))?
        } else {
            self.analysis_of(&file)?
        };
        let (text, _) = analysis.sources.by_path(&path)?;
        let offset = text::offset(text, params.get("position")?)?;
        let at = analysis.span_at(&path, offset)?;
        let found = alias_at(analysis, at)
            .and_then(|alias| alias.stands_for)
            .or_else(|| target(analysis.module.as_ref()?, &analysis.sources, at))
            .or_else(|| import_at(analysis, at))?;
        Some((found, analysis))
    }

    fn definition(&mut self, params: &Json) -> Json {
        let documents = self.documents.clone();
        let Some((found, analysis)) = self.at_position(params, false, true) else { return Json::Null };
        let Some(module) = &analysis.module else { return Json::Null };
        // Working the types out checks all that the file's functions reach.
        let types = if found.by_type() { analysis.types() } else { None };
        let locations: Vec<(String, Json)> = declarations(&found, module, &analysis.sources, types)
            .iter()
            .filter_map(|declaration| {
                let (file, text, start, end) = if declaration.library {
                    library_place(declaration.name_at)?
                } else {
                    analysis.place(declaration.name_at)?
                };
                Some((file.to_owned(), text::range(text, start, end)))
            })
            .collect();
        let locations: Vec<Json> = locations
            .into_iter()
            .map(|(file, range)| {
                Json::object([("uri", Json::string(uri_among(&documents, &file))), ("range", range)])
            })
            .collect();
        if locations.is_empty() { Json::Null } else { Json::Array(locations) }
    }

    /// Every place that refers to what the name at a position does, as locations. The
    /// declaration is among them unless the request leaves it out.
    fn references(&mut self, params: &Json) -> Json {
        let documents = self.documents.clone();
        let with_declaration =
            !matches!(params.at(&["context", "includeDeclaration"]), Some(Json::Bool(false)));
        let Some((found, analysis)) = self.at_position(params, true, true) else { return Json::Null };
        let declared: Vec<Span> = match &analysis.module {
            Some(module) => declarations(&found, module, &analysis.sources, analysis.types())
                .iter()
                .map(|declaration| declaration.name_at)
                .collect(),
            None => Vec::new(),
        };
        let locations = references(analysis, &found)
            .into_iter()
            .filter(|span| with_declaration || !declared.contains(span))
            .filter_map(|span| {
                let (file, text, start, end) = analysis.place(span)?;
                let uri = uri_among(&documents, file);
                Some(Json::object([("uri", Json::string(uri)), ("range", text::range(text, start, end))]))
            });
        Json::Array(locations.collect())
    }

    /// The analysis of a request's document's whole program, with the place of its position.
    fn at_place(&mut self, params: &Json) -> Option<(u32, &Analysis)> {
        let uri = params.at(&["textDocument", "uri"])?.as_str()?;
        let file = canonical(&text::path_of(uri)?);
        let path = text::shown(&file);
        let analysis = self.analysis(&program_of(&file))?;
        let (text, _) = analysis.sources.by_path(&path)?;
        let at = analysis.span_at(&path, text::offset(text, params.get("position")?)?)?;
        Some((at, analysis))
    }

    /// Every place that refers to what the name at a position does, renamed, as one edit. Only
    /// a program with no mistakes, whose every member is known, and only its own names.
    fn rename(&mut self, params: &Json) -> Result<Json, String> {
        let documents = self.documents.clone();
        let new_name = params.get("newName").and_then(Json::as_str).unwrap_or("").to_owned();
        if !valid_name(&new_name) {
            return Err(format!("`{new_name}` can't be a name"));
        }
        let spans = self.renaming(params, &new_name)?;
        let program = params
            .at(&["textDocument", "uri"])
            .and_then(Json::as_str)
            .and_then(text::path_of)
            .map(|file| program_of(&canonical(&file)));
        if let Some(why) = program.and_then(|program| self.breaks(&program, &spans, &new_name)) {
            return Err(why);
        }
        let Some((_, analysis)) = self.at_place(params) else { return Err(no_name()) };
        let mut changes: Vec<(String, Json)> = Vec::new();
        for span in spans {
            let Some((file, text, start, end)) = analysis.place(span) else { continue };
            let edit = Json::object([
                ("range", text::range(text, start, end)),
                ("newText", Json::string(new_name.as_str())),
            ]);
            let uri = uri_among(&documents, file);
            match changes.iter_mut().find(|(changed, _)| *changed == uri) {
                Some((_, Json::Array(edits))) => edits.push(edit),
                _ => changes.push((uri, Json::Array(vec![edit]))),
            }
        }
        Ok(Json::object([("changes", Json::Object(changes))]))
    }

    /// The places renaming the name at a position to `new_name` changes, or why it can't be.
    fn renaming(&mut self, params: &Json, new_name: &str) -> Result<Vec<Span>, String> {
        let Some((at, analysis)) = self.at_place(params) else { return Err(no_name()) };
        if analysis.checked.is_none() {
            return Err("fix the program's mistakes first, so every use of the name is known".to_owned());
        }
        if let Some(alias) = alias_at(analysis, at) {
            if alias_taken(analysis, new_name, at) {
                return Err(format!("`{new_name}` names something in this file already"));
            }
            return Ok(alias_places(analysis, &alias, at));
        }
        let Some((found, analysis)) = self.at_position(params, true, false) else { return Err(no_name()) };
        if let Target::Module(module) = &found {
            return Err(format!("`{module}` is named by its file: rename the file, and what imports it"));
        }
        if !own(analysis, &found) {
            return Err(format!("`{}` belongs to the standard library", found.name()));
        }
        if let Some(why) = called_by_name(analysis, &found, new_name) {
            return Err(why);
        }
        if let Some(at) = taken(analysis, &found, new_name) {
            return Err(format!(
                "`{new_name}` names something already, at {at}, which this would be merged with"
            ));
        }
        if enums_with_case(analysis, &found) > 1 {
            return Err(format!(
                "more than one enum has a case called `{}`: rename it where its enum is written, as `Enum.{}`",
                found.name(),
                found.name()
            ));
        }
        renamed(analysis, &found)
    }

    /// Why renaming the places at `spans` to `new_name` would leave the program with a mistake,
    /// when it would: the program is checked as renamed, and it checked before. A use the lookup
    /// misses keeps the old name and fails, and so does a new name another declaration takes, so the
    /// rename is refused, saying where, rather than made (#3002).
    fn breaks(&mut self, program: &Path, spans: &[Span], new_name: &str) -> Option<String> {
        let analysis = self.analysis(program)?;
        let mut renamed: BTreeMap<String, String> = BTreeMap::new();
        for span in spans.iter().rev() {
            let (file, text, start, end) = analysis.place(*span)?;
            let edited = renamed.entry(file.to_owned()).or_insert_with(|| text.to_owned());
            edited.replace_range(start..end, new_name);
        }
        let mut overlay = self.overlay();
        for (file, text) in renamed {
            overlay.insert(canonical(Path::new(&file)), text);
        }
        let after = analyze(program, &overlay);
        let first = after.diagnostics.first();
        let said = first.map(|mistake| {
            let at = after.place(mistake.span).map_or_else(String::new, |(file, text, start, _)| {
                let line = text.get(..start).map_or(0, |before| before.matches('\n').count()) + 1;
                format!(" at {file}:{line}")
            });
            format!("renamed, the program would have a mistake{at}: {}", mistake.message)
        });
        said.or_else(|| {
            after
                .unplaced
                .first()
                .map(|problem| format!("renamed, the program would have a mistake: {problem}"))
        })
    }

    /// A document's outline.
    fn symbols(&mut self, params: &Json) -> Json {
        let Some(file) = params.at(&["textDocument", "uri"]).and_then(Json::as_str).and_then(text::path_of)
        else {
            return Json::Null;
        };
        let file = canonical(&file);
        let path = text::shown(&file);
        let Some(analysis) = self.answering(&file, false, true) else { return Json::Null };
        let Some(module) = &analysis.module else { return Json::Null };
        Json::Array(outline(analysis, module, &path))
    }

    /// The text of the document a request is about, with the request's position in it.
    fn document_at(&self, params: &Json) -> Option<(PathBuf, String, usize)> {
        let uri = params.at(&["textDocument", "uri"]).and_then(Json::as_str)?;
        let file = canonical(&text::path_of(uri)?);
        let text = self.documents.get(uri).cloned().or_else(|| std::fs::read_to_string(&file).ok())?;
        let offset = text::offset(&text, params.get("position")?)?;
        Some((file, text, offset))
    }

    /// What can be written at a position.
    fn completion(&mut self, params: &Json) -> Json {
        let Some((file, text, offset)) = self.document_at(params) else { return Json::Null };
        let program = program_of(&file);
        // As an edit is checked: only the edited file and what it imports, typed, when the edit
        // is to bodies. A big program checked whole took seconds for each request.
        let quick = completion::mend(&text, offset).and_then(|mend| {
            let mut overlay = self.overlay();
            overlay.insert(file.clone(), mend.text.clone());
            let mut analysis = edited_bodies(self.clean.as_ref()?, &program, &overlay)?;
            analysis.typed();
            let known = completion::Known {
                module: analysis.module.as_ref()?,
                sources: &analysis.sources,
                types: Some(&analysis.checked.as_ref()?.types),
            };
            Some(completion::offer(&mend, &text::shown(&file), &known))
        });
        let items =
            quick.unwrap_or_else(|| completion::complete(&program, &file, &text, offset, self.overlay()));
        let (items, more) = completion::without_hooks(items, &text, offset);
        // Inside a call, the names of the parameters no argument gives yet come first, as `name=`.
        let unwritten = signature::unwritten(&program, &file, &text, offset, self.overlay());
        let named = unwritten.iter().enumerate().map(|(at, name)| {
            Json::object([
                ("label", Json::string(format!("{name}=").as_str())),
                ("kind", Json::number(5)),
                ("sortText", Json::string(format!("!{at:04}").as_str())),
                ("detail", Json::string("argument")),
            ])
        });
        let items: Vec<Json> = named.chain(items).collect();
        Json::object([("isIncomplete", Json::Bool(more)), ("items", Json::Array(items))])
    }

    /// The signature of the call a position is in.
    fn signature_help(&mut self, params: &Json) -> Json {
        let Some((file, text, offset)) = self.document_at(params) else { return Json::Null };
        signature::help(&program_of(&file), &file, &text, offset, self.overlay())
    }

    /// What an editor writes into a range of a document: types, parameter names and copies.
    fn inlay_hints(&mut self, params: &Json) -> Json {
        let Some(file) = params.at(&["textDocument", "uri"]).and_then(Json::as_str).and_then(text::path_of)
        else {
            return Json::Null;
        };
        let file = canonical(&file);
        let path = text::shown(&file);
        if let Some((_, _, analysis)) = self.cached.as_mut() {
            analysis.typed();
        }
        let Some(analysis) = self.answering(&file, false, false) else { return Json::Null };
        let Some((text, _)) = analysis.sources.by_path(&path) else { return Json::Null };
        let place = |key: &str| params.at(&["range", key]).and_then(|position| text::offset(text, position));
        let (from, to) = (place("start").unwrap_or(0), place("end").unwrap_or(text.len()));
        Json::Array(inlay::hints(analysis, &path, from, to))
    }

    fn hover(&mut self, params: &Json) -> Json {
        let Some((found, analysis)) = self.at_position(params, false, true) else { return Json::Null };
        let Some(module) = &analysis.module else { return Json::Null };
        let name = found.name().to_owned();
        let shown: Vec<String> = declarations(&found, module, &analysis.sources, analysis.types())
            .iter()
            .filter_map(|declaration| {
                let sources =
                    if declaration.library { &crate::library::library().sources } else { &analysis.sources };
                hover_text(declaration, &name, sources)
            })
            .collect();
        let shown = if shown.is_empty() {
            // A method written in Rust has no declaration: what the checker knows of it. Nor
            // has a builtin function: the checker's table describes it.
            match builtin_signature(&found, analysis.types()).or_else(|| builtin_function(&found)) {
                Some(signature) => vec![signature],
                None => return Json::Null,
            }
        } else {
            shown
        };
        let contents = Json::object([
            ("kind", Json::string("markdown")),
            ("value", Json::string(shown.join("\n\n---\n\n"))),
        ]);
        Json::object([("contents", contents)])
    }

    fn code_actions(&mut self, params: &Json) -> Json {
        let Some(uri) = params.at(&["textDocument", "uri"]).and_then(Json::as_str) else {
            return Json::Array(Vec::new());
        };
        let Some(file) = text::path_of(uri).map(|path| canonical(&path)) else {
            return Json::Array(Vec::new());
        };
        let path = text::shown(&file);
        let documents = self.documents.clone();
        let Some(analysis) = self.analysis_of(&file) else { return Json::Array(Vec::new()) };
        let Some((text, _)) = analysis.sources.by_path(&path) else { return Json::Array(Vec::new()) };
        let place = |key: &str| params.at(&["range", key]).and_then(|position| text::offset(text, position));
        let (Some(from), Some(to)) = (place("start"), place("end")) else { return Json::Array(Vec::new()) };
        let uri_of = |path: &str| uri_among(&documents, path);
        Json::Array(analysis.fixes(&path, from, to, &uri_of))
    }

    /// The whole document formatted, as one edit, or no edits when it's formatted already or
    /// doesn't parse.
    fn formatting(&self, params: &Json) -> Json {
        let text = params
            .at(&["textDocument", "uri"])
            .and_then(Json::as_str)
            .and_then(|uri| self.documents.get(uri));
        let Some(text) = text else { return Json::Array(Vec::new()) };
        match fennec_fmt::format(text) {
            Ok(formatted) if formatted != *text => {
                let edit = Json::object([
                    ("range", text::range(text, 0, text.len())),
                    ("newText", Json::string(formatted)),
                ]);
                Json::Array(vec![edit])
            }
            _ => Json::Array(Vec::new()),
        }
    }
}

/// `uri_of`, for when the session itself is borrowed.
/// The library file a span of the library's is in, and the span's place in its text.
fn library_place(span: Span) -> Option<(&'static str, &'static str, usize, usize)> {
    let (path, text, base) = crate::library::library().sources.file_at(span)?;
    let local = |at: u32| usize::try_from(at.saturating_sub(base)).unwrap_or(0);
    Some((path, text, local(span.start), local(span.end)))
}

fn uri_among(documents: &BTreeMap<String, String>, path: &str) -> String {
    let open = documents
        .keys()
        .find(|uri| text::path_of(uri).is_some_and(|open| text::shown(&canonical(&open)) == path));
    open.cloned().unwrap_or_else(|| text::uri_of(Path::new(path)))
}

/// A path with its links resolved, as loading a kit names its files. A file that doesn't
/// exist yet keeps its path, with its folder's links resolved.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        let folder = path.parent().and_then(|folder| std::fs::canonicalize(folder).ok());
        match (folder, path.file_name()) {
            (Some(folder), Some(name)) => folder.join(name),
            _ => path.to_path_buf(),
        }
    })
}

fn sent_to(notification: &Json, uri: &str) -> bool {
    notification.at(&["params", "uri"]).and_then(Json::as_str) == Some(uri)
}

fn publish(uri: &str, diagnostics: Vec<Json>) -> Json {
    Json::object([
        ("jsonrpc", Json::string("2.0")),
        ("method", Json::string("textDocument/publishDiagnostics")),
        ("params", Json::object([("uri", Json::string(uri)), ("diagnostics", Json::Array(diagnostics))])),
    ])
}

/// The answer to a request the editor called off, which the protocol still wants one to.
pub(crate) fn called_off(id: Json) -> Json {
    error(id, REQUEST_CANCELLED, "called off before it was answered")
}

fn error(id: Json, code: i32, message: &str) -> Json {
    let error = Json::object([("code", Json::Number(f64::from(code))), ("message", Json::string(message))]);
    Json::object([("jsonrpc", Json::string("2.0")), ("id", id), ("error", error)])
}

/// What the server can do, as `initialize` answers.
fn capabilities() -> Json {
    let sync = Json::object([
        ("openClose", Json::Bool(true)),
        ("change", Json::number(1)),
        ("save", Json::object([("includeText", Json::Bool(false))])),
    ]);
    let capabilities = Json::object([
        ("positionEncoding", Json::string("utf-16")),
        ("textDocumentSync", sync),
        ("definitionProvider", Json::Bool(true)),
        ("hoverProvider", Json::Bool(true)),
        (
            "codeActionProvider",
            Json::object([("codeActionKinds", Json::Array(vec![Json::string("quickfix")]))]),
        ),
        ("documentFormattingProvider", Json::Bool(true)),
        ("referencesProvider", Json::Bool(true)),
        ("renameProvider", Json::Bool(true)),
        ("documentSymbolProvider", Json::Bool(true)),
        ("completionProvider", Json::object([("triggerCharacters", Json::Array(vec![Json::string(".")]))])),
        ("inlayHintProvider", Json::Bool(true)),
        (
            "signatureHelpProvider",
            Json::object([("triggerCharacters", Json::Array(vec![Json::string("("), Json::string(",")]))]),
        ),
    ]);
    let info = Json::object([
        ("name", Json::string("fennec")),
        ("version", Json::string(env!("CARGO_PKG_VERSION"))),
    ]);
    Json::object([("capabilities", capabilities), ("serverInfo", info)])
}

/// Why a rename is refused where nothing is named.
fn no_name() -> String {
    "there's no name here to rename".to_owned()
}

/// A builtin function's hover, as `sorted(items, key=f) -> list[T]` and what it does, from the
/// checker's table: none is declared in a file.
fn builtin_function(target: &Target) -> Option<String> {
    let (Target::Global(name) | Target::Library { name, .. }) = target else { return None };
    let builtin = fennec_check::builtin(name).filter(|builtin| builtin.offered)?;
    let signatures: Vec<String> = builtin.signatures().collect();
    Some(format!("```fennec\n{}\n```\n\n{}\n\nbuilt in", signatures.join("\n"), builtin.doc))
}

/// The signature of a method written in Rust, of a built-in type or the standard library's, that
/// `target` calls, for a hover, since it has no declaration to show: `def split(self, str) ->
/// list[str]`, and which type it's built into.
fn builtin_signature(target: &Target, types: Option<&fennec_check::Types>) -> Option<String> {
    let Target::Member { object, name, function } = target else { return None };
    let ty = match crate::typed::expr(types?, function, *object)? {
        fennec_check::Type::Optional(inner) => *inner,
        other => other,
    };
    let shown = fennec_check::builtin_method_shown(&ty, name)?;
    Some(format!("```fennec\n{shown}\n```\n\nbuilt into `{ty}`"))
}
