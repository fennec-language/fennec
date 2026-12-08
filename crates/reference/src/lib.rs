//! The language reference, written from `examples/`, so what it says is what runs. Every
//! example is a test, so nothing in the page can stop working unnoticed.
//!
//! An example says which decisions in `docs/decisions.md` it shows, with a comment like
//! `# decision: Collections are values.` at its top. A decision of the language that no example
//! shows is listed as planned, however far along it is.
//!
//! The pages aren't kept in the repository, so adding an example can't conflict with anything:
//! an index with the contents and what's planned, and a page for each section. The website's
//! build writes them, with `fennec-reference`, and so does `fennec dev reference`. This
//! crate has nothing else in it, so that build doesn't compile the compiler.

use std::fmt::Write as _;
use std::path::Path;

mod std_api;

/// Where the pages go, an index and one for each section.
const PAGES: &str = "site/src/pages/reference";

/// Where the reference was one page, before it was split: a copy an older build left would take
/// `/reference/` from the index.
const ONE_PAGE: &str = "site/src/pages/reference.md";

/// What says a comment names a decision.
const DECISION: &str = "# decision: ";

/// The sections of the decisions the index lists as planned: those about the language, rather
/// than its tools or the project around it, and the one that holds everything not built yet.
const LANGUAGE: [&str; 14] = [
    "Values and memory",
    "Collections",
    "Layout",
    "Allocation",
    "Determinism",
    "Functions and types",
    "Lifetimes",
    "Standard library",
    "Visibility",
    "Files and kits",
    "Concurrency",
    "Syntax",
    "Planned, not built",
    "Native code",
];

/// What every page starts with, below its heading.
const LEDE: &str = "<p class=\"lede\">Every program here runs as part of Fennec's tests, and prints what's shown. So this is what the language does today, not what it's meant to do.</p>

> Written by `fennec dev reference` from `examples/`. Change the examples, not this page.
";

/// A page's front matter, its heading and the lede, for a page `depth` folders below `src`.
fn header(title: &str, description: &str, depth: usize) -> String {
    let layout = format!("{}layouts/Doc.astro", "../".repeat(depth));
    // It's a YAML string in double quotes, where `\` starts an escape.
    let description = description.replace('`', "").replace('"', "'").replace('\\', "\\\\");
    format!(
        "---\nlayout: {layout}\ntitle: {title}\ndescription: \"{description}\"\n---\n\n# {title}\n\n{LEDE}"
    )
}

/// A section's page, by its name: `Values and memory` is `values-and-memory`.
fn slug(section: &str) -> String {
    let words: Vec<String> = section
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.join("-")
}

/// A decision, by its section and its bold opening words.
struct Decision {
    section: String,
    text: String,
}

/// An example program.
struct Example {
    name: String,
    source: String,
    output: String,
}

impl Example {
    fn decisions(&self) -> impl Iterator<Item = &str> {
        self.source.lines().filter_map(|line| line.strip_prefix(DECISION))
    }

    /// The first sentence of the comment it starts with, if it starts with one.
    fn about(&self) -> String {
        let comment: Vec<&str> = self
            .source
            .lines()
            .filter(|line| !line.starts_with(DECISION))
            .map_while(|line| line.strip_prefix("# "))
            .collect();
        let text = comment.join(" ");
        text.split_once(". ").map_or(text.as_str(), |(first, _)| first).trim_end_matches('.').to_owned()
    }

    /// Its source, without the comments that are only for this page.
    fn shown(&self) -> String {
        let kept: Vec<&str> = self.source.lines().filter(|line| !line.starts_with(DECISION)).collect();
        kept.join("\n").trim().to_owned()
    }

    fn write_to(&self, page: &mut String, level: &str) {
        let _ = writeln!(page, "\n{level} `{}`\n", self.name);
        let _ = writeln!(page, "```fennec\n{}\n```", self.shown());
        let output = self.output.trim_end();
        if !output.is_empty() {
            let _ = writeln!(page, "\nIt prints:\n\n```text\n{output}\n```");
        }
    }
}

/// The decisions in the text of `docs/decisions.md`, in order. A line in a code block is code,
/// so a `## ` comment there isn't a section.
fn decisions(text: &str) -> Vec<Decision> {
    let mut section = String::new();
    let mut found = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        } else if in_code {
        } else if let Some(heading) = line.strip_prefix("## ") {
            heading.clone_into(&mut section);
        } else if let Some(bold) = line.strip_prefix("**").and_then(|rest| rest.split_once("**")) {
            found.push(Decision { section: section.clone(), text: bold.0.to_owned() });
        }
    }
    found
}

/// The pages, each by the file it's written to in `PAGES`, the index first, or what's wrong with
/// the examples.
fn pages(text: &str, examples: &[Example]) -> Result<Vec<(String, String)>, Vec<String>> {
    let decisions = decisions(text);
    let stale = stale(&decisions, examples);
    if !stale.is_empty() {
        return Err(stale);
    }
    let examples_of = |decision: &Decision| -> Vec<&Example> {
        examples.iter().filter(|example| example.decisions().any(|named| named == decision.text)).collect()
    };
    let mut index = header(
        "Language reference",
        "Fennec as it runs today, written from examples that are all tested.",
        2,
    );
    index.push_str("\n## Contents\n\n");
    let mut written = Vec::new();
    let mut headings: Vec<&str> = Vec::new();
    for decision in &decisions {
        if !headings.contains(&decision.section.as_str()) {
            headings.push(&decision.section);
        }
    }
    for section in &headings {
        let shown: Vec<&Decision> = decisions
            .iter()
            .filter(|decision| decision.section == *section && !examples_of(decision).is_empty())
            .collect();
        if shown.is_empty() {
            continue;
        }
        let about = format!(
            "Fennec's {}, as it runs today, written from examples that are all tested.",
            section.to_lowercase()
        );
        let mut page = header(section, &about, 2);
        for decision in &shown {
            let _ = writeln!(page, "\n## {}", decision.text);
            for example in examples_of(decision) {
                example.write_to(&mut page, "###");
            }
        }
        let _ = writeln!(
            index,
            "- [{section}](/reference/{}/): {}",
            slug(section),
            counted(shown.len(), "decision")
        );
        written.push((format!("{}.md", slug(section)), page));
    }
    let others: Vec<&Example> =
        examples.iter().filter(|example| example.decisions().next().is_none()).collect();
    if !others.is_empty() {
        let _ = writeln!(
            index,
            "- [More examples](/reference/more-examples/): {}",
            counted(others.len(), "example")
        );
        written.extend(more_examples(&others));
    }
    index.push_str(
        "\n## Planned\n\nNo example shows these yet, so don't rely on them. Some are partly built, and some aren't \
         started. [The decisions](https://github.com/fennec-language/fennec/blob/main/docs/decisions.md) say why \
         each was made.\n",
    );
    for section in LANGUAGE {
        let planned: Vec<&Decision> = decisions
            .iter()
            .filter(|decision| decision.section == section && examples_of(decision).is_empty())
            .collect();
        if planned.is_empty() {
            continue;
        }
        let _ = writeln!(index, "\n### {section}\n");
        for decision in planned {
            let _ = writeln!(index, "- {}", decision.text);
        }
    }
    written.insert(0, ("index.md".to_owned(), index));
    Ok(written)
}

/// Each decision an example names that isn't in `decisions`, said as an error.
fn stale(decisions: &[Decision], examples: &[Example]) -> Vec<String> {
    examples
        .iter()
        .flat_map(|example| example.decisions().map(move |named| (&example.name, named)))
        .filter(|(_, named)| !decisions.iter().any(|decision| decision.text == *named))
        .map(|(name, named)| format!("{name} names a decision that isn't in docs/decisions.md: {named}"))
        .collect()
}

/// The pages of the examples that name no decision. Most examples are these, so each has a page
/// of its own, and one page lists them, with what each starts by saying it shows.
fn more_examples(others: &[&Example]) -> Vec<(String, String)> {
    let mut list = header("More examples", "Examples that show no one decision, all tested.", 2);
    list.push('\n');
    let mut written = Vec::new();
    for example in others {
        let about = example.about();
        let link = format!("[`{0}`](/reference/examples/{0}/)", example.name);
        let _ =
            if about.is_empty() { writeln!(list, "- {link}") } else { writeln!(list, "- {link}: {about}") };
        let mut own = header(&example.name, &about, 3);
        let _ = writeln!(own, "\n[More examples](/reference/more-examples/)");
        example.write_to(&mut own, "##");
        written.push((format!("examples/{}.md", example.name), own));
    }
    written.push(("more-examples.md".to_owned(), list));
    written
}

/// `count` of `what`, as `1 decision` or `3 decisions`.
fn counted(count: usize, what: &str) -> String {
    if count == 1 { format!("1 {what}") } else { format!("{count} {what}s") }
}

/// Every example in a folder, in name order. Its output is what it's tested to print.
fn examples(folder: &Path) -> std::io::Result<Vec<Example>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "fen") {
            let name = path.file_stem().map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
            let source = std::fs::read_to_string(&path)?;
            let output = std::fs::read_to_string(path.with_extension("out")).unwrap_or_default();
            found.push(Example { name, source, output });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Writes the pages and the standard library's API pages, or with `check` only makes sure they can
/// be written: that every decision the examples name exists, and std's source can be read. Runs
/// from the repository, giving back what's wrong.
pub fn write(check: bool) -> Result<(), String> {
    let text = std::fs::read_to_string("docs/decisions.md")
        .map_err(|err| format!("run this from the repository: {err}"))?;
    let examples =
        examples(Path::new("examples")).map_err(|err| format!("run this from the repository: {err}"))?;
    let made = pages(&text, &examples).map_err(|problems| problems.join("\nerror: "))?;
    if check {
        std_api::pages(Path::new("."))?;
        return Ok(());
    }
    let _ = std::fs::remove_file(ONE_PAGE);
    let _ = std::fs::remove_dir_all(PAGES);
    std::fs::create_dir_all(PAGES).map_err(|err| format!("couldn't make {PAGES}: {err}"))?;
    for (file, page) in made {
        let at = Path::new(PAGES).join(&file);
        if let Some(folder) = at.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|err| format!("couldn't make {}: {err}", folder.display()))?;
        }
        std::fs::write(at, page).map_err(|err| format!("couldn't write {PAGES}/{file}: {err}"))?;
    }
    std_api::write(Path::new("."))
}

#[cfg(test)]
mod tests {
    use super::{Example, decisions, pages};

    const DECISIONS: &str = "## Collections\n\n**Lists are values.** Why.\n\n**Lists are long.** Why.\n\n\
                             ## License\n\n**It's free,** and more.\n";

    fn example(source: &str) -> Example {
        Example { name: "lists".to_owned(), source: source.to_owned(), output: "3\n".to_owned() }
    }

    /// The page written to `file`.
    fn page<'a>(made: &'a [(String, String)], file: &str) -> &'a str {
        made.iter()
            .find(|(name, _)| name == file)
            .map_or_else(|| panic!("no {file} in {made:?}"), |(_, page)| page)
    }

    #[test]
    fn an_example_shows_the_decisions_it_names_and_the_rest_are_planned() {
        let source = "# decision: Lists are values.\ndef main(stdout: Stdout):\n    stdout.print(3)\n";
        let made = pages(DECISIONS, &[example(source)]).unwrap();
        let shown = page(&made, "collections.md");
        assert!(shown.contains("\n# Collections\n"), "{shown}");
        assert!(shown.contains("## Lists are values.\n\n### `lists`"), "{shown}");
        assert!(shown.contains("It prints:\n\n```text\n3\n```"), "{shown}");
        assert!(!shown.contains("# decision:") && !shown.contains("Lists are long"), "{shown}");
        let index = page(&made, "index.md");
        assert_eq!(made[0].0, "index.md");
        assert!(
            index.contains("## Contents\n\n- [Collections](/reference/collections/): 1 decision\n"),
            "{index}"
        );
        let (_, planned) = index.split_once("## Planned").unwrap();
        assert!(planned.contains("### Collections\n\n- Lists are long.\n"), "{index}");
        assert!(!planned.contains("Lists are values"), "{index}");
        assert!(!index.contains("It's free"), "only the language's decisions are planned: {index}");
    }

    #[test]
    fn an_example_that_names_no_decision_is_still_shown() {
        let made = pages(DECISIONS, &[example("# Lists, made with `\\` and \"quotes\". And more.\nx = 1\n")])
            .unwrap();
        let listed = page(&made, "more-examples.md");
        let about = "Lists, made with `\\` and \"quotes\"";
        assert!(
            listed.contains(&format!("\n- [`lists`](/reference/examples/lists/): {about}\n")),
            "{listed}"
        );
        let own = page(&made, "examples/lists.md");
        assert!(own.starts_with("---\nlayout: ../../../layouts/Doc.astro\n"), "{own}");
        // The description is a YAML string in double quotes.
        assert!(own.contains("description: \"Lists, made with \\\\ and 'quotes'\"\n"), "{own}");
        assert!(own.contains("\n## `lists`\n"), "{own}");
        assert!(
            page(&made, "index.md").contains("- [More examples](/reference/more-examples/): 1 example\n")
        );
    }

    #[test]
    fn naming_a_decision_that_isnt_there_is_an_error() {
        let problems = pages(DECISIONS, &[example("# decision: Lists are short.\nx = 1\n")]).unwrap_err();
        assert_eq!(problems, ["lists names a decision that isn't in docs/decisions.md: Lists are short."]);
    }

    /// A `## ` comment in a decision's code is code, not a section.
    #[test]
    fn a_heading_in_a_code_block_is_not_a_section() {
        let text = "## Concurrency\n\n```fennec\n## Sends back each line.\ndef echo():\n```\n**Servers are parallel.** Why.\n";
        let found = decisions(text);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].section.as_str(), found[0].text.as_str()),
            ("Concurrency", "Servers are parallel.")
        );
    }

    #[test]
    fn a_sections_page_is_named_by_its_words() {
        assert_eq!(super::slug("Values and memory"), "values-and-memory");
        assert_eq!(super::slug("SIMD and GPU"), "simd-and-gpu");
    }
}
