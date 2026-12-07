//! The protocol, line in and line out, for both generations, with a stand-in for the app.
//! Expected lines are compared as JSON values: the order of keys is not part of JSON.

use std::cell::RefCell;

use serde_json::{Value, json};

use super::*;
use crate::client::Answer;
use crate::tools::NOT_RUNNING;

/// Answers every call with `answer`, and keeps the calls.
struct Fake {
    answer: Answer,
    calls: RefCell<Vec<(String, Value)>>,
}

impl Backend for &Fake {
    fn call(&self, method: &str, params: Value) -> Answer {
        self.calls.borrow_mut().push((method.to_owned(), params));
        self.answer.clone()
    }
}

fn fake(answer: Answer) -> Fake {
    Fake {
        answer,
        calls: RefCell::default(),
    }
}

fn brief() -> Fake {
    fake(Answer::Ok {
        text: "# Atlas".into(),
        data: json!({"project": {"id": "p1"}}),
    })
}

/// The answer to `line`, as a JSON value; `None` when there is none.
fn answer(backend: &Fake, line: &str) -> Option<Value> {
    Server::new(backend).answer_line(line.as_bytes())
}

fn golden(backend: &Fake, line: &str, expected: &str) {
    let expected: Value = serde_json::from_str(expected).unwrap();
    assert_eq!(answer(backend, line), Some(expected), "{line}");
}

const STATELESS_META: &str = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[test]
fn initialize_agrees_on_a_session_version() {
    let app = brief();
    for (asked, agreed) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        // Unknown, or the stateless one: the newest session-based version.
        ("2024-11-05", "2025-11-25"),
        ("2026-07-28", "2025-11-25"),
    ] {
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{asked}","capabilities":{{}},"clientInfo":{{"name":"test","version":"1"}}}}}}"#
        );
        let expected = format!(
            r#"{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":"{agreed}","capabilities":{{"tools":{{"listChanged":false}}}},"serverInfo":{{"name":"trama-mcp","title":"Trama","version":"{}"}},"instructions":{}}}}}"#,
            version(),
            json!(INSTRUCTIONS)
        );
        golden(&app, &line, &expected);
    }
}

#[test]
fn the_session_generation_lists_and_calls_tools() {
    let app = brief();
    // `notifications/initialized` gets no answer.
    assert_eq!(
        answer(
            &app,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        ),
        None
    );
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":"a","result":{}}"#,
    );
    let list = answer(&app, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
    assert_eq!(list["result"], tools::list());
    assert!(list["result"].get("resultType").is_none());
    // Caching hints belong to the stateless generation only.
    assert!(list["result"].get("ttlMs").is_none());
    assert!(list["result"].get("cacheScope").is_none());

    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"project_brief","arguments":{"project":"p1"}}}"#,
        r##"{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"# Atlas"}],"structuredContent":{"project":{"id":"p1"}},"isError":false}}"##,
    );
    assert_eq!(
        app.calls.borrow().as_slice(),
        [("project_brief".to_owned(), json!({"project": "p1"}))]
    );
}

#[test]
fn every_tool_is_read_only_with_a_schema() {
    let list = tools::list();
    let tools = list["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "list_projects",
            "project_brief",
            "task_brief",
            "search",
            "read_source",
            "person"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert!(!tool["description"].as_str().unwrap().is_empty());
    }
    assert_eq!(
        tools[2]["inputSchema"]["required"],
        json!(["project", "task"])
    );
    assert_eq!(tools[3]["inputSchema"]["required"], json!(["query"]));
    assert_eq!(
        tools[3]["inputSchema"]["properties"]["limit"]["maximum"],
        50
    );
}

#[test]
fn the_stateless_generation_discovers_and_marks_results_complete() {
    let app = brief();
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":"d","method":"server/discover","params":{{{STATELESS_META}}}}}"#
    );
    let expected = format!(
        r#"{{"jsonrpc":"2.0","id":"d","result":{{"resultType":"complete","ttlMs":3600000,"cacheScope":"public","supportedVersions":["2026-07-28","2025-11-25","2025-06-18"],"capabilities":{{"tools":{{}}}},"instructions":{},"_meta":{{"io.modelcontextprotocol/serverInfo":{{"name":"trama-mcp","title":"Trama","version":"{}"}}}}}}}}"#,
        json!(INSTRUCTIONS),
        version()
    );
    golden(&app, &line, &expected);

    let list = answer(
        &app,
        &format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{{{STATELESS_META}}}}}"#
        ),
    )
    .unwrap();
    assert_eq!(list["result"]["resultType"], "complete");
    assert_eq!(list["result"]["ttlMs"], 3_600_000);
    assert_eq!(list["result"]["cacheScope"], "public");
    assert_eq!(list["result"]["tools"], tools::list()["tools"]);

    golden(
        &app,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"list_projects",{STATELESS_META}}}}}"#
        ),
        r##"{"jsonrpc":"2.0","id":2,"result":{"resultType":"complete","content":[{"type":"text","text":"# Atlas"}],"structuredContent":{"project":{"id":"p1"}},"isError":false}}"##,
    );
    // No arguments: an empty object to the app.
    assert_eq!(
        app.calls.borrow()[0],
        ("list_projects".to_owned(), json!({}))
    );
    golden(
        &app,
        &format!(r#"{{"jsonrpc":"2.0","id":3,"method":"ping","params":{{{STATELESS_META}}}}}"#),
        r#"{"jsonrpc":"2.0","id":3,"result":{"resultType":"complete"}}"#,
    );
}

#[test]
fn an_unknown_version_gets_the_protocol_error() {
    let app = brief();
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32022,"message":"Unsupported protocol version","data":{"supported":["2026-07-28","2025-11-25","2025-06-18"],"requested":"1900-01-01"}}}"#,
    );
    // The stateless version without the client's capabilities is malformed.
    let missing = answer(
        &app,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
    )
    .unwrap();
    assert_eq!(missing["error"]["code"], code::INVALID_PARAMS);
    // `server/discover` without a version, and `initialize` with the stateless one.
    for line in [
        r#"{"jsonrpc":"2.0","id":3,"method":"server/discover"}"#.to_owned(),
        format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"initialize","params":{{{STATELESS_META}}}}}"#
        ),
    ] {
        assert_eq!(
            answer(&app, &line).unwrap()["error"]["code"],
            code::METHOD_NOT_FOUND,
            "{line}"
        );
    }
}

#[test]
fn malformed_messages_get_json_rpc_errors() {
    let app = brief();
    golden(
        &app,
        "{not json",
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#,
    );
    golden(
        &app,
        "[1,2]",
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}}"#,
    );
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":4,"error":{"code":-32601,"message":"Method not found"}}"#,
    );
    golden(
        &app,
        r#"{"jsonrpc":"1.0","id":5,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":5,"error":{"code":-32600,"message":"Invalid Request"}}"#,
    );
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":{"x":1},"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid Request"}}"#,
    );
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":6,"method":"ping","params":[1]}"#,
        r#"{"jsonrpc":"2.0","id":6,"error":{"code":-32602,"message":"`params` must be an object."}}"#,
    );
    golden(
        &app,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"delete_everything"}}"#,
        r#"{"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"Unknown tool: delete_everything"}}"#,
    );
    // Invalid UTF-8 is not JSON.
    let server = Server::new(&app);
    assert_eq!(
        server.answer_line(b"{\"x\":\"\xff\"}").unwrap()["error"]["code"],
        code::PARSE_ERROR
    );
    // Notifications, known or not, and responses get nothing back.
    for line in [
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
        r#"{"jsonrpc":"2.0","method":"anything"}"#,
        r#"{"jsonrpc":"2.0","id":9,"result":{}}"#,
    ] {
        assert_eq!(answer(&app, line), None, "{line}");
    }
    assert!(app.calls.borrow().is_empty());
}

#[test]
fn failures_are_tool_results_with_is_error() {
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"person","arguments":{"person":"x"}}}"#;
    let not_running = fake(Answer::Unavailable);
    let result = answer(&not_running, call).unwrap()["result"].clone();
    assert_eq!(result["isError"], true);
    assert_eq!(result["content"][0]["text"], NOT_RUNNING);
    assert!(NOT_RUNNING.starts_with(
        "Trama is not running, or agents are not allowed to read this library: open Trama and turn on"
    ));
    assert_eq!(result["structuredContent"]["error"]["code"], "not_running");

    let not_found = fake(Answer::Error {
        code: "not_found".into(),
        message: "No such person.".into(),
    });
    let result = answer(&not_found, call).unwrap()["result"].clone();
    assert_eq!(result["isError"], true);
    assert_eq!(result["content"][0]["text"], "No such person.");
    assert_eq!(result["structuredContent"]["error"]["code"], "not_found");

    // Arguments that are not an object never reach the app.
    let app = brief();
    let result = answer(
        &app,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search","arguments":"oauth"}}"#,
    )
    .unwrap()["result"]
        .clone();
    assert_eq!(result["isError"], true);
    assert!(app.calls.borrow().is_empty());
}

#[test]
fn serve_answers_line_by_line() {
    let app = brief();
    let input = "\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{bad\n";
    let mut output = Vec::new();
    crate::serve(input.as_bytes(), &mut output, &app).unwrap();
    let lines: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["result"], json!({}));
    assert_eq!(lines[1]["error"]["code"], code::PARSE_ERROR);
}
