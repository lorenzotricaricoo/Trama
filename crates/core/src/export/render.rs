//! The files as Markdown, in the language of a [`Format`]. In a bundle the names of
//! sources, projects and people link to their files ([`Links`]); saved alone, a file has
//! no link at all.

use std::collections::HashMap;

use super::Format;
use super::documents::{
    ItemDoc, OverviewDoc, PersonDoc, ProjectDoc, SourceDoc, TranscriptLine, speaker,
};
use super::names::record_stem;
use crate::knowledge::brief::markdown::{cites, clock};
use crate::knowledge::brief::{BriefEntry, plain_markdown};
use crate::knowledge::views::{PersonView, ProjectView, SourceRow};

/// Where the files of a bundle are, by the id of their record, relative to the file being
/// written (`../meetings/2027-01-15-kickoff.md`).
#[derive(Debug, Clone, Default)]
pub struct Links {
    pub sources: HashMap<String, String>,
    pub projects: HashMap<String, String>,
    pub people: HashMap<String, String>,
    /// The copy of a document's file, by the document's id (#433).
    pub originals: HashMap<String, String>,
}

/// `text` (already escaped) as a link to `path`, or as it is without one. The paths are
/// the export's own file names: plain ASCII, nothing to escape.
fn linked(text: String, path: Option<&String>) -> String {
    match path {
        Some(path) => format!("[{text}]({path})"),
        None => text,
    }
}

/// Text of a model inside a line of Markdown that keeps its emphasis: a link, an image or
/// HTML in it stays text, so nothing in it hides where it points.
fn safe_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']' | '<' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A block of Markdown a model wrote (a summary), kept readable: its paragraphs, lists
/// and emphasis stay; a link, an image or HTML becomes text ([`safe_inline`]); a heading
/// becomes a bold line, so it can't take the place of the file's own headings.
pub fn safe_block(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            if lines.last().is_some_and(|last| !last.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        let indent = (line.len() - line.trim_start().len()).min(8);
        let rest = line.trim_start();
        let pad = " ".repeat(indent);
        let hashes = rest.chars().take_while(|&c| c == '#').count();
        let shown = if (1..=6).contains(&hashes) && rest[hashes..].starts_with(' ') {
            format!("**{}**", safe_inline(rest[hashes..].trim()))
        } else if let Some(item) = ["- ", "* ", "+ "]
            .iter()
            .find_map(|mark| rest.strip_prefix(mark))
        {
            format!("{pad}- {}", safe_inline(item.trim()))
        } else if let Some(quote) = rest.strip_prefix("> ") {
            format!("> {}", safe_inline(quote.trim()))
        } else {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            match rest[digits..].strip_prefix(". ") {
                Some(item) if (1..=9).contains(&digits) => {
                    format!("{pad}{}. {}", &rest[..digits], safe_inline(item.trim()))
                }
                _ => plain_line(rest),
            }
        };
        lines.push(shown);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// A line of prose that opens no block: [`safe_inline`], with a mark that would open a
/// list or a heading escaped.
fn plain_line(text: &str) -> String {
    let out = safe_inline(text);
    let opens = |rest: &str| rest.is_empty() || rest.starts_with(' ');
    if out.starts_with(['#', '-', '+', '*', '=']) && opens(&out[1..]) {
        return format!("\\{out}");
    }
    out
}

/// The lines under `## {title}`, with a blank line after; nothing when `body` is empty.
fn section(lines: &mut Vec<String>, title: &str, body: Vec<String>) {
    if body.is_empty() {
        return;
    }
    lines.extend([format!("## {title}"), String::new()]);
    lines.extend(body);
    lines.push(String::new());
}

/// The name of a person as the pages say it: "You" for the user before they give one.
fn person_name(format: &Format, person: &PersonView) -> String {
    if person.name.is_empty() && person.is_me {
        format.t("export-you")
    } else {
        person.name.clone()
    }
}

/// The name of a source as the lists give it, in the format's language.
pub fn source_name(format: &Format, source: &SourceRow) -> String {
    match (source.title.trim(), source.preview.as_deref()) {
        ("", Some(preview)) if !preview.trim().is_empty() => preview.to_owned(),
        ("", _) if source.kind == "meeting" => format.t1(
            "export-untitled-meeting",
            "date",
            &format.day(source.occurred_at),
        ),
        ("", _) => format.t("export-untitled-note"),
        (title, _) => title.to_owned(),
    }
}

/// The stem of a source's file: its day, then its name (`2027-01-15-atlas-kickoff`), or
/// its kind for a source with no name of its own (`2027-01-15-meeting`).
pub fn source_stem(format: &Format, source: &SourceRow) -> String {
    let untitled = source.title.trim().is_empty()
        && source
            .preview
            .as_deref()
            .is_none_or(|preview| preview.trim().is_empty());
    let title = if untitled {
        String::new()
    } else {
        source_name(format, source)
    };
    record_stem(
        Some(&format.day(source.occurred_at)),
        &title,
        &format.t1("export-source-kind", "kind", source.kind),
    )
}

/// The stem of a project page's file: its name.
pub fn project_stem(project: &ProjectView) -> String {
    record_stem(None, &project.name, "project")
}

/// The stem of a person page's file: their name ("you" for the user with none).
pub fn person_stem(format: &Format, person: &PersonView) -> String {
    record_stem(None, &person_name(format, person), "person")
}

fn kind_name(format: &Format, kind: &str) -> String {
    format.t1("export-item-kind", "kind", kind)
}

fn state_name(format: &Format, state: &str) -> String {
    format.t1("export-item-state", "state", state)
}

/// The sources of a page, numbered as its citations are: `1. Kickoff — meeting, 2027-01-15`.
fn source_lines(format: &Format, sources: &[SourceRow], links: &Links) -> Vec<String> {
    sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            format!(
                "{}. {} — {}, {}",
                index + 1,
                linked(
                    plain_markdown(&source_name(format, source)),
                    links.sources.get(&source.id)
                ),
                format.t1("export-source-kind", "kind", source.kind),
                format.day(source.occurred_at),
            )
        })
        .collect()
}

fn project_names(projects: &[ProjectView], links: &Links) -> String {
    projects
        .iter()
        .map(|project| {
            linked(
                plain_markdown(&project.name),
                links.projects.get(&project.id),
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn people_names(format: &Format, people: &[PersonView], links: &Links) -> String {
    people
        .iter()
        .map(|person| {
            linked(
                plain_markdown(&person_name(format, person)),
                links.people.get(&person.id),
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A line of a page's list: an item of the project or the person page with its date,
/// owner, due day and citations; `said_apart` names its kind, for the less certain ones.
fn entry_line(format: &Format, entry: &BriefEntry, said_apart: bool) -> String {
    let label = if said_apart {
        format!("{}: ", kind_name(format, entry.kind))
    } else {
        String::new()
    };
    let text = label + &plain_markdown(&entry.text);
    let line = match entry.kind {
        "decision" => {
            let date = entry
                .decided_on
                .clone()
                .unwrap_or_else(|| format.day(entry.created_at));
            format!("- {text} ({date})")
        }
        "action" => {
            let details: Vec<String> = [
                entry
                    .owner
                    .as_ref()
                    .map(|owner| plain_markdown(&person_name(format, owner))),
                entry
                    .due_on
                    .as_ref()
                    .map(|due| format.t1("export-due", "date", due)),
                (entry.state == "dropped").then(|| state_name(format, "dropped")),
            ]
            .into_iter()
            .flatten()
            .collect();
            let mark = if entry.state == "open" { "[ ]" } else { "[x]" };
            if details.is_empty() {
                format!("- {mark} {text}")
            } else {
                format!("- {mark} {text} — {}", details.join(" · "))
            }
        }
        _ => format!("- {text}"),
    };
    line + &cites(&entry.citations)
}

/// The overview, a paragraph per section.
fn overview_lines(overview: &[OverviewDoc]) -> Vec<String> {
    let mut lines = Vec::new();
    for section in overview {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(
            section
                .statements
                .iter()
                .map(|statement| plain_markdown(&statement.text) + &cites(&statement.citations))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    lines
}

/// `- Date: 2027-01-15`, the lines under a file's title, without the empty ones.
fn facts(rows: Vec<(String, String)>) -> Vec<String> {
    rows.into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| format!("- {label}: {value}"))
        .collect()
}

/// The line of an item taken from a source, with its state and details, then its quotes.
fn item_lines(format: &Format, item: &ItemDoc, said_apart: bool) -> Vec<String> {
    let label = if said_apart {
        format!("{}: ", kind_name(format, item.kind))
    } else {
        String::new()
    };
    let details: Vec<String> = [
        Some(state_name(format, item.state)),
        item.owner.as_ref().map(|owner| {
            format.t1(
                "export-owner",
                "name",
                &plain_markdown(&person_name(format, owner)),
            )
        }),
        item.due_on
            .as_ref()
            .map(|due| format.t1("export-due", "date", due)),
        item.decided_on
            .as_ref()
            .map(|day| format.t1("export-decided", "date", day)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut lines = vec![format!(
        "- {label}{} — {}",
        plain_markdown(&item.text),
        details.join(" · ")
    )];
    for quote in &item.quotes {
        // A meeting's minute, or a PDF's page.
        let at = quote
            .at_ms
            .map(clock)
            .or_else(|| {
                quote
                    .page
                    .map(|page| format.t1("export-page", "page", &page.to_string()))
            })
            .map(|at| format!(" ({at})"))
            .unwrap_or_default();
        lines.push(format!("  > {}{at}", plain_markdown(&quote.text)));
    }
    lines
}

/// What the curator took from a source: the confident items by kind, then the less
/// certain ones.
fn found_lines(format: &Format, items: &[ItemDoc]) -> Vec<String> {
    let mut lines = Vec::new();
    for (kind, title) in [
        ("decision", "export-decisions"),
        ("requirement", "export-requirements"),
        ("action", "export-actions"),
        ("openQuestion", "export-questions"),
    ] {
        let of_kind: Vec<&ItemDoc> = items
            .iter()
            .filter(|item| item.confident && item.kind == kind)
            .collect();
        if of_kind.is_empty() {
            continue;
        }
        lines.extend([format!("### {}", format.t(title)), String::new()]);
        lines.extend(
            of_kind
                .iter()
                .flat_map(|item| item_lines(format, item, false)),
        );
        lines.push(String::new());
    }
    let unsure: Vec<&ItemDoc> = items.iter().filter(|item| !item.confident).collect();
    if !unsure.is_empty() {
        lines.extend([
            format!("### {}", format.t("export-less-certain")),
            String::new(),
        ]);
        lines.extend(
            unsure
                .iter()
                .flat_map(|item| item_lines(format, item, true)),
        );
        lines.push(String::new());
    }
    lines.pop();
    lines
}

fn transcript_line(format: &Format, line: &TranscriptLine) -> String {
    let labels = format.labels();
    let who = match line.speaker {
        speaker::ME => &labels.me,
        speaker::OTHERS => &labels.others,
        _ => &labels.note,
    };
    format!(
        "**{} · {}:** {}",
        clock(line.at_ms),
        plain_markdown(who),
        plain_markdown(&line.text)
    )
}

/// A meeting or a note as Markdown.
pub fn render_source(doc: &SourceDoc, format: &Format, links: &Links) -> String {
    let row = &doc.row;
    let meeting = row.kind == "meeting";
    let mut lines = vec![
        format!("# {}", plain_markdown(&source_name(format, row))),
        String::new(),
    ];
    let date = if meeting {
        format.moment(row.occurred_at)
    } else {
        format.day(row.occurred_at)
    };
    let mut rows = vec![(format.t("export-date"), date)];
    if let Some(duration) = row.duration_ms.filter(|_| meeting) {
        rows.push((format.t("export-duration"), clock(duration)));
    }
    rows.push((
        format.t("export-projects"),
        project_names(&doc.projects, links),
    ));
    rows.push((
        format.t("export-people"),
        people_names(format, &doc.people, links),
    ));
    if let Some(file) = &doc.file {
        rows.push((
            format.t("export-original"),
            linked(safe_inline(&file.file_name), links.originals.get(&row.id)),
        ));
    }
    lines.extend(facts(rows));
    lines.push(String::new());

    if let Some(summary) = &doc.summary {
        let mut body = safe_block(&summary.body);
        if !summary.key_points.is_empty() {
            if !body.is_empty() {
                body.push(String::new());
            }
            body.extend([
                format!("### {}", format.t("export-key-points")),
                String::new(),
            ]);
            body.extend(summary.key_points.iter().map(|point| {
                let at = point
                    .at_ms
                    .map(|at| format!(" ({})", clock(at)))
                    .unwrap_or_default();
                format!("- {}{at}", plain_markdown(&point.text))
            }));
        }
        section(&mut lines, &format.t("export-summary"), body);
    }

    // A document's text was read from a file someone else wrote: kept as text, as a
    // summary is, so nothing in it hides where it points.
    if let Some(text) = doc.text.as_ref().filter(|_| row.kind == "document") {
        section(&mut lines, &format.t("export-text"), safe_block(text));
    } else if let Some(text) = &doc.text {
        let body: Vec<String> = text
            .replace("\r\n", "\n")
            .trim()
            .lines()
            .map(|line| line.trim_end().to_owned())
            .collect();
        section(&mut lines, &format.t("export-text"), body);
    }

    let found = match row.kind {
        "meeting" => "export-from-meeting",
        "document" => "export-from-document",
        _ => "export-from-note",
    };
    section(
        &mut lines,
        &format.t(found),
        found_lines(format, &doc.items),
    );

    if meeting {
        let mut body = Vec::new();
        for line in &doc.transcript {
            body.extend([transcript_line(format, line), String::new()]);
        }
        body.pop();
        if body.is_empty() {
            body.push(format.t("export-no-transcript"));
        }
        section(&mut lines, &format.t("export-transcript"), body);
    }

    finish(lines)
}

/// A project page as Markdown.
pub fn render_project(doc: &ProjectDoc, format: &Format, links: &Links) -> String {
    let project = &doc.project;
    let mut lines = vec![
        format!("# {}", plain_markdown(&project.name)),
        String::new(),
    ];
    let aliases: Vec<String> = project.aliases.iter().map(|a| plain_markdown(a)).collect();
    let header = facts(vec![(format.t("export-also-called"), aliases.join(", "))]);
    if !header.is_empty() {
        lines.extend(header);
        lines.push(String::new());
    }
    if project.archived {
        lines.extend([format.t("export-archived"), String::new()]);
    }
    if !project.description.trim().is_empty() {
        section(
            &mut lines,
            &format.t("export-description"),
            vec![plain_markdown(&project.description)],
        );
    }
    section(
        &mut lines,
        &format.t("export-overview"),
        overview_lines(&doc.overview),
    );
    for (kind, entries) in &doc.sections {
        let title = match *kind {
            "decision" => "export-decisions",
            "requirement" => "export-requirements",
            "action" => "export-actions",
            _ => "export-questions",
        };
        section(
            &mut lines,
            &format.t(title),
            entries
                .iter()
                .map(|entry| entry_line(format, entry, false))
                .collect(),
        );
    }
    section(
        &mut lines,
        &format.t("export-less-certain"),
        doc.less_certain
            .iter()
            .map(|entry| entry_line(format, entry, true))
            .collect(),
    );
    section(
        &mut lines,
        &format.t("export-people"),
        doc.people
            .iter()
            .map(|person| {
                let name = linked(
                    plain_markdown(&person_name(format, person)),
                    links.people.get(&person.id),
                );
                if person.role.is_empty() {
                    format!("- {name}")
                } else {
                    format!("- {name} — {}", plain_markdown(&person.role))
                }
            })
            .collect(),
    );
    section(
        &mut lines,
        &format.t("export-sources"),
        source_lines(format, &doc.sources, links),
    );
    finish(lines)
}

/// A person page as Markdown.
pub fn render_person(doc: &PersonDoc, format: &Format, links: &Links) -> String {
    let person = &doc.person;
    let mut lines = vec![
        format!("# {}", plain_markdown(&person_name(format, person))),
        String::new(),
    ];
    let aliases: Vec<String> = person.aliases.iter().map(|a| plain_markdown(a)).collect();
    let header = facts(vec![
        (format.t("export-role"), plain_markdown(&person.role)),
        (format.t("export-also-called"), aliases.join(", ")),
        (
            format.t("export-projects"),
            project_names(&doc.projects, links),
        ),
    ]);
    if !header.is_empty() {
        lines.extend(header);
        lines.push(String::new());
    }
    section(
        &mut lines,
        &format.t("export-overview"),
        overview_lines(&doc.overview),
    );
    section(
        &mut lines,
        &format.t("export-actions"),
        doc.actions
            .iter()
            .map(|entry| entry_line(format, entry, false))
            .collect(),
    );
    section(
        &mut lines,
        &format.t("export-less-certain"),
        doc.less_certain
            .iter()
            .map(|entry| entry_line(format, entry, true))
            .collect(),
    );
    section(
        &mut lines,
        &format.t("export-mentions"),
        doc.mentions
            .iter()
            .map(|mention| {
                format!(
                    "- {}{}",
                    plain_markdown(&mention.quote),
                    cites(std::slice::from_ref(&mention.citation))
                )
            })
            .collect(),
    );
    section(
        &mut lines,
        &format.t("export-sources"),
        source_lines(format, &doc.sources, links),
    );
    finish(lines)
}

/// The lines as one text, ending with a single `\n`.
fn finish(lines: Vec<String>) -> String {
    format!("{}\n", lines.join("\n").trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_keeps_its_lists_and_emphasis_but_no_link_nor_html() {
        let text = "## Decisions\n\n- **OAuth** for [the SSO](https://evil.example)\n  \
                    * nested <script>x</script>\n\n\n1. first\n> said\n# \n![img](x.png)\nplain - text";
        assert_eq!(
            safe_block(text),
            vec![
                "**Decisions**",
                "",
                "- **OAuth** for \\[the SSO\\](https://evil.example)",
                "  - nested \\<script\\>x\\</script\\>",
                "",
                "1. first",
                "> said",
                "\\#",
                "!\\[img\\](x.png)",
                "plain - text",
            ]
        );
    }
}
