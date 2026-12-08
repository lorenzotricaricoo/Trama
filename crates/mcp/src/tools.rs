//! The tools of ADR 0011: each one is a method of the local API with the same name and
//! the same parameters. All read-only.

use serde_json::{Value, json};

use crate::client::{Answer, Backend};

/// What every tool answers when no app does.
pub const NOT_RUNNING: &str = "Trama is not running, or agents are not allowed to read this \
library: open Trama and turn on \"Let agents read this library\" in Settings, then try again.";

/// A parameter of a tool: its name, its JSON schema, and whether it is required.
type Param = (&'static str, fn() -> Value, bool);

/// A tool: its name (the method of the local API), title, description and parameters.
struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    params: &'static [Param],
}

fn id_schema(of: &str) -> Value {
    json!({"type": "string", "description": format!("The id of the {of}, as other tools give it.")})
}

fn project_id() -> Value {
    id_schema("project (from `list_projects` or `search`)")
}

fn person_id() -> Value {
    id_schema("person (from a brief or `search`)")
}

fn source_id() -> Value {
    id_schema("source: a meeting, a note or a document (from a citation or `search`)")
}

fn task() -> Value {
    json!({"type": "string", "description": "The task, in words: what you are about to do."})
}

fn query() -> Value {
    json!({"type": "string", "description": "Words to find; every word must match."})
}

fn limit() -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": 50, "default": 10,
           "description": "At most this many sources."})
}

fn page() -> Value {
    json!({"type": "integer", "minimum": 1, "default": 1,
           "description": "The page; the answer says how many there are."})
}

const TOOLS: [Tool; 6] = [
    Tool {
        name: "list_projects",
        title: "List projects",
        description: "The user's projects in Trama, with their state, a one-line \
            description and counts of decisions, open actions and sources, with the less \
            certain ones counted apart when there are any. Start here to \
            pick the project a question or a task is about.",
        params: &[],
    },
    Tool {
        name: "project_brief",
        title: "Project brief",
        description: "The brief of one project, built from the user's meetings and notes: \
            goal, requirements, decisions with their date, open actions with owner and due \
            date, open questions and people, each with numbered citations of its sources. \
            When the overview was written before the latest changes it says since when \
            (`overviewStaleSince`): the lists are current. What the library does not \
            record is listed as missing.",
        params: &[("project", project_id, true)],
    },
    Tool {
        name: "task_brief",
        title: "Task brief",
        description: "For one project and a task described in words, only the items of the \
            brief and the passages of its sources that share words with the task (full-text \
            matching, no semantic search). Use `project_brief` for the whole picture.",
        params: &[("project", project_id, true), ("task", task, true)],
    },
    Tool {
        name: "search",
        title: "Search",
        description: "Full-text search on the user's meetings, notes and documents (their \
            text, transcripts and summaries) and on the knowledge built from them \
            (projects, people, items), with excerpts and where they come from. Results \
            have every word of the query; when nothing does, they have some of its words, \
            most words first, and `matched` says so (`all` or `some`).",
        params: &[("query", query, true), ("limit", limit, false)],
    },
    Tool {
        name: "read_source",
        title: "Read a source",
        description: "One meeting, note or document: its summary and its transcript or \
            text, in pages. Use it for the exact words behind a citation.",
        params: &[("source", source_id, true), ("page", page, false)],
    },
    Tool {
        name: "person",
        title: "Person",
        description: "What is known about a person: role, other names, the overview of \
            their page (and since when it misses the latest changes, `overviewStaleSince`), \
            projects, open actions and the sources they appear in.",
        params: &[("person", person_id, true)],
    },
];

/// The answer of `tools/list`: every tool with its input schema, marked read-only.
pub fn list() -> Value {
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| {
            let properties: serde_json::Map<String, Value> = tool
                .params
                .iter()
                .map(|(name, schema, _)| ((*name).to_owned(), schema()))
                .collect();
            let required: Vec<&str> = tool
                .params
                .iter()
                .filter(|(_, _, required)| *required)
                .map(|(name, _, _)| *name)
                .collect();
            json!({
                "name": tool.name,
                "title": tool.title,
                "description": tool.description,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false,
                },
                "annotations": {
                    "title": tool.title,
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false,
                },
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// Whether `name` is one of the tools.
pub fn exists(name: &str) -> bool {
    TOOLS.iter().any(|tool| tool.name == name)
}

/// A tool's result, as MCP has it: text for the model, the data for clients that read
/// it, and `isError` when the call failed. A failure is a result, never a JSON-RPC error,
/// so the model sees it and can act on it.
fn result(text: String, data: Value, is_error: bool) -> Value {
    json!({
        "content": [{"type": "text", "text": text}],
        "structuredContent": data,
        "isError": is_error,
    })
}

fn failure(code: &str, message: String) -> Value {
    let data = json!({"error": {"code": code, "message": message}});
    result(message, data, true)
}

/// Calls the tool `name` (one of [`exists`]) with `arguments`, through `backend`.
pub fn call(backend: &dyn Backend, name: &str, arguments: Value) -> Value {
    let params = match arguments {
        Value::Null => json!({}),
        Value::Object(map) => Value::Object(map),
        _ => {
            return failure("invalid_params", "The arguments must be an object.".into());
        }
    };
    match backend.call(name, params) {
        Answer::Ok { text, data } => {
            // MCP wants structured content to be an object.
            let data = if data.is_object() {
                data
            } else {
                json!({ "data": data })
            };
            result(text, data, false)
        }
        Answer::Error { code, message } => failure(&code, message),
        Answer::Unavailable => failure("not_running", NOT_RUNNING.into()),
        Answer::Untrusted => failure("untrusted", crate::client::UNTRUSTED.into()),
        Answer::Failed(message) => failure("failed", message),
    }
}
