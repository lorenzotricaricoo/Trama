//! Prompts, reply schemas and reply checks of the curator, versioned together as
//! [`PROMPT_VERSION`].
//!
//! The prompts and schemas are those of the evaluation (`evals/curator/prompts/`,
//! `evals/curator/schemas/`), so the evaluation measures what the app sends. Two
//! differences, both tested:
//!
//! - the assignment can also propose a project that is not in the list (`new_project`,
//!   one more rule in the prompt and one more property in the schema);
//! - "Italian", the language the evaluation set is written in, becomes the language of
//!   the source.
//!
//! Any change to a prompt, a schema or the way the input is written needs a new version.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::KnownProject;
use crate::providers::structured::is_placeholder;
use crate::providers::{ErrorKind, JsonSchema, Message, ProviderError};
use crate::summary::prompt::language_name;

/// Version of the prompts, schemas and input format below.
pub const PROMPT_VERSION: &str = "curator-v1";

pub(crate) const ASSIGNMENT_PROMPT: &str = include_str!("prompts/assignment.txt");
pub(crate) const EXTRACTION_PROMPT: &str = include_str!("prompts/extraction.txt");
pub(crate) const FILTER_PROMPT: &str = include_str!("prompts/filter.txt");
pub(crate) const ASSIGNMENT_SCHEMA: &str = include_str!("schemas/assignment.schema.json");
pub(crate) const EXTRACTION_SCHEMA: &str = include_str!("schemas/extraction.schema.json");
pub(crate) const FILTER_SCHEMA: &str = include_str!("schemas/filter.schema.json");

/// The instruction that ends every system prompt. The client asks for the schema as a
/// `json_schema` response format, and adds the schema to the prompt itself when a
/// provider refuses it.
const FORMAT_HINT: &str = "\nRespond with the JSON object only.";

/// One step of the pipeline, one model call each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Assignment,
    Extraction,
    Filter,
}

impl Step {
    /// The name in the evaluation (`task` of `calls.jsonl`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assignment => "assignment",
            Self::Extraction => "extraction",
            Self::Filter => "filter",
        }
    }
}

/// The system prompt of a step, in the source's language.
pub(crate) fn system(step: Step, language: &str, projects: &[KnownProject]) -> String {
    let template = match step {
        Step::Assignment => ASSIGNMENT_PROMPT,
        Step::Extraction => EXTRACTION_PROMPT,
        Step::Filter => FILTER_PROMPT,
    };
    let mut prompt = template.replace("{format_hint}", FORMAT_HINT);
    if step == Step::Assignment {
        prompt = prompt.replace("{projects}", &project_block(projects));
    }
    in_language(&prompt, language)
}

/// The prompts and schemas say "Italian" where they mean the language of the source.
fn in_language(text: &str, language: &str) -> String {
    let name = language_name(language);
    if name == "Italian" {
        text.to_owned()
    } else {
        text.replace("Italian", &name)
    }
}

/// The known projects as the assignment prompt lists them.
pub(crate) fn project_block(projects: &[KnownProject]) -> String {
    if projects.is_empty() {
        return "(no projects yet)".to_owned();
    }
    projects
        .iter()
        .map(|p| {
            let aliases: Vec<&str> = p
                .aliases
                .iter()
                .map(|a| a.trim())
                .filter(|a| !a.is_empty())
                .collect();
            let aliases = if aliases.is_empty() {
                String::new()
            } else {
                format!(" (also called: {})", aliases.join(", "))
            };
            format!(
                "- {}: {}{aliases} — {}",
                p.id,
                p.name.trim(),
                one_line(&p.description)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The schema of a step. The assignment lists the known project ids; with none, any id
/// is accepted by the schema and refused afterwards.
pub(crate) fn schema(step: Step, language: &str, projects: &[KnownProject]) -> JsonSchema {
    let (name, text) = match step {
        Step::Assignment => ("curator_assignment", ASSIGNMENT_SCHEMA),
        Step::Extraction => ("curator_extraction", EXTRACTION_SCHEMA),
        Step::Filter => ("curator_filter", FILTER_SCHEMA),
    };
    let mut schema: Value =
        serde_json::from_str(&in_language(text, language)).expect("curator schemas are JSON");
    if step == Step::Assignment {
        let id = &mut schema["properties"]["assignments"]["items"]["properties"]["project_id"];
        if projects.is_empty() {
            if let Some(object) = id.as_object_mut() {
                object.remove("enum");
            }
        } else {
            id["enum"] = json!(projects.iter().map(|p| p.id.as_str()).collect::<Vec<_>>());
        }
    }
    JsonSchema {
        name: name.to_owned(),
        schema,
        strict: true,
    }
}

/// The header of the user message. `part` is (index from 1, count) for a long source.
pub(crate) fn source_header(source_type: &str, date: &str, part: Option<(usize, usize)>) -> String {
    match part {
        Some((index, count)) => {
            format!("SOURCE (type: {source_type}, date: {date}, part {index} of {count})")
        }
        None => format!("SOURCE (type: {source_type}, date: {date})"),
    }
}

/// The user message with the source text, as in the evaluation.
pub(crate) fn source_user(header: &str, text: &str) -> String {
    format!("{header}\n-----\n{}\n-----", text.trim())
}

/// A candidate as the filter sees it: its index and the extracted fields.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ActionView<'a> {
    pub index: usize,
    pub text: &'a str,
    pub owner: Option<&'a str>,
    pub status: &'a str,
    pub evidence: &'a str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RequirementView<'a> {
    pub index: usize,
    pub text: &'a str,
    pub evidence: &'a str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CandidatesView<'a> {
    pub actions: Vec<ActionView<'a>>,
    pub requirements: Vec<RequirementView<'a>>,
}

/// The filter's user message: the source and the candidates, indented by one space like
/// the evaluation's `json.dumps(..., indent=1)`.
pub(crate) fn filter_user(header: &str, text: &str, candidates: &CandidatesView<'_>) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    candidates
        .serialize(&mut serializer)
        .expect("candidates serialize");
    let json = String::from_utf8(out).expect("JSON is UTF-8");
    format!("{}\n\nCANDIDATES\n{json}", source_user(header, text))
}

pub(crate) fn messages(system: String, user: String) -> Vec<Message> {
    vec![Message::system(system), Message::user(user)]
}

// Replies, following the schemas.

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct AssignmentReply {
    pub assignments: Vec<AssignmentRow>,
    pub decision_confidence: f64,
    #[serde(default)]
    pub new_project: Option<NewProjectRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct AssignmentRow {
    pub project_id: String,
    pub confidence: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct NewProjectRow {
    pub name: String,
    pub description: String,
    pub evidence: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct ExtractionReply {
    pub people: Vec<PersonRow>,
    pub decisions: Vec<DecisionRow>,
    pub actions: Vec<ActionRow>,
    pub requirements: Vec<TextRow>,
    pub open_questions: Vec<TextRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct PersonRow {
    pub name: String,
    pub role: Option<String>,
    pub evidence: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct DecisionRow {
    pub text: String,
    pub date: Option<String>,
    pub reason: Option<String>,
    pub supersedes: Option<String>,
    pub evidence: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct ActionRow {
    pub text: String,
    pub owner: Option<String>,
    pub status: String,
    pub evidence: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct TextRow {
    pub text: String,
    pub evidence: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct FilterReply {
    pub actions: Vec<VerdictRow>,
    pub requirements: Vec<VerdictRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct VerdictRow {
    pub index: i64,
    pub keep: bool,
    pub reason: String,
    pub confidence: f64,
}

// Checks of the curator's own, on top of the client's (ADR 0009: a reply with empty
// fields, a confidence of 0 or text that is not a sentence is retried).

/// Problems that make a reply degenerate, as paths; empty when it is fine.
#[derive(Default)]
struct Problems(Vec<String>);

impl Problems {
    fn confidence(&mut self, path: String, value: f64) {
        if !value.is_finite() || value <= 0.0 {
            self.0.push(format!("{path}.confidence"));
        }
    }

    /// Text that should say something: at least a few letters, not a placeholder.
    fn text(&mut self, path: String, text: &str, min_letters: usize) {
        if is_placeholder(text) || text.chars().filter(|c| c.is_alphabetic()).count() < min_letters
        {
            self.0.push(path);
        }
    }

    fn into_result(self) -> Result<(), ProviderError> {
        if self.0.is_empty() {
            return Ok(());
        }
        Err(ProviderError::new(
            ErrorKind::Degenerate {
                fields: self.0.clone(),
            },
            format!("curator reply with empty fields: {}", self.0.join(", ")),
        ))
    }
}

/// Letters an item text needs to count as a sentence.
const MIN_TEXT_LETTERS: usize = 3;
/// Letters a name needs.
const MIN_NAME_LETTERS: usize = 2;

fn parse<T: for<'de> Deserialize<'de>>(value: &Value) -> Result<T, ProviderError> {
    serde_json::from_value(value.clone())
        .map_err(|err| ProviderError::new(ErrorKind::SchemaMismatch, err.to_string()))
}

pub(crate) fn check_assignment(value: &Value) -> Result<(), ProviderError> {
    let reply: AssignmentReply = parse(value)?;
    let mut problems = Problems::default();
    for (i, row) in reply.assignments.iter().enumerate() {
        problems.confidence(format!("$.assignments[{i}]"), row.confidence);
        problems.text(
            format!("$.assignments[{i}].reason"),
            &row.reason,
            MIN_TEXT_LETTERS,
        );
    }
    if let Some(new) = &reply.new_project {
        problems.confidence("$.new_project".into(), new.confidence);
        problems.text("$.new_project.name".into(), &new.name, MIN_NAME_LETTERS);
        problems.text(
            "$.new_project.evidence".into(),
            &new.evidence,
            MIN_TEXT_LETTERS,
        );
    }
    problems.into_result()
}

pub(crate) fn check_extraction(value: &Value) -> Result<(), ProviderError> {
    let reply: ExtractionReply = parse(value)?;
    let mut problems = Problems::default();
    for (i, row) in reply.people.iter().enumerate() {
        let path = format!("$.people[{i}]");
        problems.confidence(path.clone(), row.confidence);
        problems.text(format!("{path}.name"), &row.name, MIN_NAME_LETTERS);
        problems.text(format!("{path}.evidence"), &row.evidence, MIN_NAME_LETTERS);
    }
    let mut texts = |kind: &str, rows: Vec<(&str, &str, f64)>| {
        for (i, (text, evidence, confidence)) in rows.into_iter().enumerate() {
            let path = format!("$.{kind}[{i}]");
            problems.confidence(path.clone(), confidence);
            problems.text(format!("{path}.text"), text, MIN_TEXT_LETTERS);
            problems.text(format!("{path}.evidence"), evidence, MIN_TEXT_LETTERS);
        }
    };
    texts(
        "decisions",
        reply
            .decisions
            .iter()
            .map(|r| (r.text.as_str(), r.evidence.as_str(), r.confidence))
            .collect(),
    );
    texts(
        "actions",
        reply
            .actions
            .iter()
            .map(|r| (r.text.as_str(), r.evidence.as_str(), r.confidence))
            .collect(),
    );
    texts(
        "requirements",
        reply
            .requirements
            .iter()
            .map(|r| (r.text.as_str(), r.evidence.as_str(), r.confidence))
            .collect(),
    );
    texts(
        "open_questions",
        reply
            .open_questions
            .iter()
            .map(|r| (r.text.as_str(), r.evidence.as_str(), r.confidence))
            .collect(),
    );
    problems.into_result()
}

/// The filter must judge every candidate: a verdict missing for one of them is a
/// degenerate reply too.
pub(crate) fn check_filter(
    value: &Value,
    actions: usize,
    requirements: usize,
) -> Result<(), ProviderError> {
    let reply: FilterReply = parse(value)?;
    let mut problems = Problems::default();
    for (kind, rows, count) in [
        ("actions", &reply.actions, actions),
        ("requirements", &reply.requirements, requirements),
    ] {
        for (i, row) in rows.iter().enumerate() {
            problems.confidence(format!("$.{kind}[{i}]"), row.confidence);
            problems.text(
                format!("$.{kind}[{i}].reason"),
                &row.reason,
                MIN_TEXT_LETTERS,
            );
        }
        for index in 0..count {
            if !rows
                .iter()
                .any(|row| usize::try_from(row.index).is_ok_and(|i| i == index))
            {
                problems.0.push(format!("$.{kind}: no verdict for {index}"));
            }
        }
    }
    problems.into_result()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects() -> Vec<KnownProject> {
        vec![
            KnownProject {
                id: "faro".into(),
                name: "Portale Faro".into(),
                aliases: vec![],
                description: "Portale web\nself-service.".into(),
            },
            KnownProject {
                id: "marea".into(),
                name: "Marea".into(),
                aliases: vec!["DWH".into(), " ".into()],
                description: "Migrazione.".into(),
            },
        ]
    }

    fn eval_file(path: &str) -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator");
        std::fs::read_to_string(root.join(path)).unwrap()
    }

    /// The evaluation measures what the app sends: a prompt or schema changed on one side
    /// only fails here. Change both, and the version.
    #[test]
    fn prompts_and_schemas_match_the_evaluation() {
        assert_eq!(EXTRACTION_PROMPT, eval_file("prompts/extraction.txt"));
        assert_eq!(FILTER_PROMPT, eval_file("prompts/filter.txt"));
        let new_project_rule = ASSIGNMENT_PROMPT
            .lines()
            .find(|line| line.starts_with("- \"new_project\""))
            .unwrap();
        assert_eq!(
            ASSIGNMENT_PROMPT.replace(&format!("{new_project_rule}\n"), ""),
            eval_file("prompts/assignment.txt")
        );
        for (ours, theirs) in [
            (EXTRACTION_SCHEMA, "schemas/extraction.schema.json"),
            (FILTER_SCHEMA, "schemas/filter.schema.json"),
        ] {
            let ours: Value = serde_json::from_str(ours).unwrap();
            let theirs: Value = serde_json::from_str(&eval_file(theirs)).unwrap();
            assert_eq!(ours, theirs);
        }
        let mut ours: Value = serde_json::from_str(ASSIGNMENT_SCHEMA).unwrap();
        ours["properties"]
            .as_object_mut()
            .unwrap()
            .remove("new_project");
        ours["required"] = json!(["assignments", "decision_confidence"]);
        let theirs: Value =
            serde_json::from_str(&eval_file("schemas/assignment.schema.json")).unwrap();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn projects_are_listed_like_the_evaluation() {
        assert_eq!(
            project_block(&projects()),
            "- faro: Portale Faro — Portale web self-service.\n\
             - marea: Marea (also called: DWH) — Migrazione."
        );
        assert_eq!(project_block(&[]), "(no projects yet)");
        let prompt = system(Step::Assignment, "it", &projects());
        assert!(prompt.contains("PROJECTS\n- faro: Portale Faro"));
        assert!(prompt.ends_with("Respond with the JSON object only."));
        assert!(!prompt.contains('{'), "{prompt}");
    }

    #[test]
    fn prompts_name_the_source_language() {
        let it = system(Step::Extraction, "it", &[]);
        assert!(it.contains("Write \"text\" in Italian"));
        let en = system(Step::Extraction, "en-GB", &[]);
        assert!(en.contains("Write \"text\" in English"));
        assert!(!en.contains("Italian"));
        let schema = schema(Step::Filter, "de", &[]);
        assert!(schema.schema.to_string().contains("Short reason in German"));
    }

    #[test]
    fn the_assignment_schema_lists_the_known_ids() {
        let with = schema(Step::Assignment, "it", &projects());
        let id = &with.schema["properties"]["assignments"]["items"]["properties"]["project_id"];
        assert_eq!(id["enum"], json!(["faro", "marea"]));
        let without = schema(Step::Assignment, "it", &[]);
        let id = &without.schema["properties"]["assignments"]["items"]["properties"]["project_id"];
        assert!(id.get("enum").is_none());
        assert_eq!(with.name, "curator_assignment");
        assert!(with.strict);
    }

    #[test]
    fn filter_candidates_are_written_like_python_json_with_indent_one() {
        let view = CandidatesView {
            actions: vec![ActionView {
                index: 0,
                text: "Implementare il magic link",
                owner: None,
                status: "open",
                evidence: "lo implementi tu?",
            }],
            requirements: vec![],
        };
        assert_eq!(
            filter_user("SOURCE (type: note, date: 2026-01-01)", " testo \n", &view),
            "SOURCE (type: note, date: 2026-01-01)\n-----\ntesto\n-----\n\nCANDIDATES\n{\n \"actions\": [\n  {\n   \"index\": 0,\n   \"text\": \"Implementare il magic link\",\n   \"owner\": null,\n   \"status\": \"open\",\n   \"evidence\": \"lo implementi tu?\"\n  }\n ],\n \"requirements\": []\n}"
        );
    }

    #[test]
    fn zero_confidence_and_empty_texts_are_degenerate() {
        let good = json!({"people": [{"name": "Elena", "role": null, "evidence": "Ciao Elena", "confidence": 0.9}],
            "decisions": [], "actions": [{"text": "Mandare la stima", "owner": "Marco", "status": "open",
            "evidence": "la stima?", "confidence": 0.8}], "requirements": [], "open_questions": []});
        assert!(check_extraction(&good).is_ok());
        let mut zero = good.clone();
        zero["actions"][0]["confidence"] = json!(0.0);
        let err = check_extraction(&zero).unwrap_err();
        assert_eq!(
            err.kind,
            ErrorKind::Degenerate {
                fields: vec!["$.actions[0].confidence".into()]
            }
        );
        let mut short = good;
        short["actions"][0]["text"] = json!("x1");
        assert!(check_extraction(&short).is_err());
    }

    #[test]
    fn the_filter_must_judge_every_candidate() {
        let reply = json!({"actions": [{"index": 0, "keep": true, "reason": "Impegno preso", "confidence": 0.9}],
            "requirements": []});
        assert!(check_filter(&reply, 1, 0).is_ok());
        let err = check_filter(&reply, 2, 1).unwrap_err();
        let ErrorKind::Degenerate { fields } = err.kind else {
            panic!("{err:?}")
        };
        assert_eq!(
            fields,
            [
                "$.actions: no verdict for 1",
                "$.requirements: no verdict for 0"
            ]
        );
    }

    #[test]
    fn assignments_need_a_confidence_and_a_reason() {
        let ok = json!({"assignments": [{"project_id": "faro", "confidence": 0.9, "reason": "Parla del pilota"}],
            "decision_confidence": 0.9, "new_project": null});
        assert!(check_assignment(&ok).is_ok());
        let bad = json!({"assignments": [{"project_id": "faro", "confidence": 0, "reason": "..."}],
            "decision_confidence": 0.9, "new_project": null});
        assert!(check_assignment(&bad).is_err());
    }
}
