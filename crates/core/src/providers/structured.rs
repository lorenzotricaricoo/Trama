//! Checking structured (JSON) replies.
//!
//! Spike #12 found replies that are valid JSON and match the schema but carry nothing:
//! empty strings, zero confidence, placeholder or garbled text. They must be retried, not
//! stored (principle A4). A reply goes through three checks:
//!
//! 1. it parses as JSON (a Markdown code fence around it is tolerated);
//! 2. it matches the schema: types, required properties, enums, array items (the subset of
//!    JSON Schema the tasks use);
//! 3. it is not degenerate: no required string is empty or a placeholder, and the reply
//!    is not made only of empty strings and zeros.
//!
//! One shape is repaired before the schema check, because it loses nothing: a list or an
//! object written as a JSON string (`"actions": "[{…}]"`), which a model answering off
//! the schema does (#342). The string is decoded where the schema expects that type and
//! the content decodes to it; the decoded reply then goes through every check, as if the
//! model had written it properly. Nothing else is repaired: a missing field is never
//! filled in, so nothing the model left out is taken as "nothing found".

use serde_json::{Map, Value};

use super::error::{ErrorKind, ProviderError};

/// Text that models write instead of content and that is never content, in any field.
const NEVER_CONTENT: &[&str] = &[
    "string",
    "null",
    "undefined",
    "n/a",
    "...",
    "…",
    "placeholder",
    "lorem ipsum",
];

/// Text that models write instead of content but that can be real in a short field (a
/// person called "Na", a project called "Todo"): refused only in prose fields.
const PROSE_PLACEHOLDERS: &[&str] = &["na", "nil", "todo", "tbd", "text", "example", "none"];

/// Parses and checks a structured reply against `schema`.
pub fn parse_structured(content: &str, schema: &Value) -> Result<Value, ProviderError> {
    let text = strip_code_fence(content);
    if text.is_empty() {
        return Err(ProviderError::new(
            ErrorKind::EmptyReply,
            "no JSON in reply",
        ));
    }
    let mut value: Value = serde_json::from_str(text).map_err(|err| {
        ProviderError::new(ErrorKind::InvalidJson, format!("reply is not JSON: {err}"))
    })?;
    decode_quoted_json(&mut value, schema);
    let mut mismatches = Vec::new();
    check_schema(&value, schema, "$", &mut mismatches);
    if !mismatches.is_empty() {
        return Err(ProviderError::new(
            ErrorKind::SchemaMismatch,
            mismatches.join("; "),
        ));
    }
    let fields = degenerate_fields(&value, schema);
    if !fields.is_empty() {
        return Err(ProviderError::new(
            ErrorKind::Degenerate {
                fields: fields.clone(),
            },
            format!("empty or placeholder fields: {}", fields.join(", ")),
        ));
    }
    Ok(value)
}

/// The first JSON object in a prompted reply, without the prose around it. A reply that
/// is JSON already (an array included) is returned whole, so the schema check sees what
/// the model wrote. Otherwise each `{` is tried in turn until one starts an object: the
/// JSON parser handles nesting, quoted braces and escapes, and stops before any trailing
/// commentary.
pub(super) fn prompted_object(content: &str) -> &str {
    if serde_json::from_str::<serde::de::IgnoredAny>(strip_code_fence(content)).is_ok() {
        return content;
    }
    for (start, _) in content.match_indices('{') {
        let candidate = &content[start..];
        let mut stream =
            serde_json::Deserializer::from_str(candidate).into_iter::<serde::de::IgnoredAny>();
        if matches!(stream.next(), Some(Ok(_))) {
            return &candidate[..stream.byte_offset()];
        }
    }
    content
}

/// Removes a Markdown code fence (```json … ```) around the reply.
fn strip_code_fence(content: &str) -> &str {
    let text = content.trim();
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    let rest = rest.split_once('\n').map_or("", |(_, body)| body);
    rest.trim_end().strip_suffix("```").unwrap_or(rest).trim()
}

/// Whether a string carries no content as prose: [`lacks_content`], or a word such as
/// "TODO" or "none" that models write instead of a sentence.
pub fn is_placeholder(text: &str) -> bool {
    lacks_content(text) || PROSE_PLACEHOLDERS.contains(&text.trim().to_lowercase().as_str())
}

/// Whether a string carries no content in any field, a name included: blank, no letter or
/// digit at all, a template slot such as `<title>`, or a word that is never content
/// (`string`, `null`, `N/A`…).
pub(crate) fn lacks_content(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.chars().any(char::is_alphanumeric)
        || (trimmed.starts_with('<') && trimmed.ends_with('>'))
        || NEVER_CONTENT.contains(&trimmed.to_lowercase().as_str())
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_matches(value: &Value, expected: &str) -> bool {
    let actual = type_name(value);
    actual == expected || (expected == "number" && actual == "integer")
}

/// The types `schema` allows at its level, if it says.
fn expected_types(schema: &Map<String, Value>) -> Vec<&str> {
    match schema.get("type") {
        Some(Value::String(expected)) => vec![expected.as_str()],
        Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// Decodes, in place, a JSON string where `schema` expects an array or an object and
/// does not allow a string, when the string's content is JSON of an allowed type: the
/// model quoted a list or an object (#342). Then goes down into the value, decoded or
/// not, so a quoted list inside a quoted object is decoded too. Anything else is left
/// as it is, for the schema check to refuse.
fn decode_quoted_json(value: &mut Value, schema: &Value) {
    let Some(schema) = schema.as_object() else {
        return;
    };
    let expected = expected_types(schema);
    if let Value::String(text) = value
        && !expected.contains(&"string")
        && let Ok(decoded) = serde_json::from_str::<Value>(text)
        && matches!(decoded, Value::Array(_) | Value::Object(_))
        && expected.iter().any(|t| type_matches(&decoded, t))
    {
        *value = decoded;
    }
    match value {
        Value::Object(object) => {
            if let Some(Value::Object(properties)) = schema.get("properties") {
                for (name, property) in properties {
                    if let Some(child) = object.get_mut(name) {
                        decode_quoted_json(child, property);
                    }
                }
            }
        }
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for item in items {
                    decode_quoted_json(item, item_schema);
                }
            }
        }
        _ => {}
    }
}

fn check_schema(value: &Value, schema: &Value, path: &str, out: &mut Vec<String>) {
    let Some(schema) = schema.as_object() else {
        return;
    };
    match schema.get("type") {
        Some(Value::String(expected)) if !type_matches(value, expected) => {
            out.push(format!(
                "{path}: expected {expected}, got {}",
                type_name(value)
            ));
            return;
        }
        Some(Value::Array(types))
            if !types
                .iter()
                .filter_map(Value::as_str)
                .any(|t| type_matches(value, t)) =>
        {
            out.push(format!("{path}: unexpected {}", type_name(value)));
            return;
        }
        _ => {}
    }
    if let Some(Value::Array(allowed)) = schema.get("enum")
        && !allowed.contains(value)
    {
        out.push(format!("{path}: value not in enum"));
    }
    match value {
        Value::Object(object) => check_object(object, schema, path, out),
        Value::Array(items) => {
            if let Some(item_schema) = schema.get("items") {
                for (i, item) in items.iter().enumerate() {
                    check_schema(item, item_schema, &format!("{path}[{i}]"), out);
                }
            }
        }
        _ => {}
    }
}

fn check_object(
    object: &Map<String, Value>,
    schema: &Map<String, Value>,
    path: &str,
    out: &mut Vec<String>,
) {
    for name in required(schema) {
        if !object.contains_key(name) {
            out.push(format!("{path}.{name}: missing"));
        }
    }
    if let Some(Value::Object(properties)) = schema.get("properties") {
        for (name, property) in properties {
            if let Some(child) = object.get(name) {
                check_schema(child, property, &format!("{path}.{name}"), out);
            }
        }
    }
}

fn required(schema: &Map<String, Value>) -> impl Iterator<Item = &str> {
    schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// Paths of the fields that make a schema-valid reply degenerate; empty if it is fine.
pub fn degenerate_fields(value: &Value, schema: &Value) -> Vec<String> {
    let mut fields = Vec::new();
    required_placeholders(value, schema, "$", "", true, &mut fields);
    if fields.is_empty() {
        let mut leaves = Leaves::default();
        leaves.visit(value, schema, "");
        if leaves.any && !leaves.meaningful {
            fields.push("$".to_owned());
        }
    }
    fields
}

/// Fields that carry natural-language prose in Trama's structured replies.
fn field_lacks_content(field: &str, text: &str) -> bool {
    match field {
        "body" | "summary" | "evidence" | "text" | "key_points" | "description" | "reason" => {
            is_placeholder(text)
        }
        _ => lacks_content(text),
    }
}

/// Collects required strings (and strings inside required arrays) that are placeholders.
fn required_placeholders(
    value: &Value,
    schema: &Value,
    path: &str,
    field: &str,
    is_required: bool,
    out: &mut Vec<String>,
) {
    let schema = schema.as_object();
    // A value the schema lists explicitly (an enum such as "none") is never a placeholder.
    let allowed = schema
        .and_then(|s| s.get("enum"))
        .and_then(Value::as_array)
        .is_some_and(|values| values.contains(value));
    match value {
        Value::String(text) if is_required && !allowed && field_lacks_content(field, text) => {
            out.push(path.to_owned());
        }
        Value::Object(object) => {
            let Some(schema) = schema else { return };
            let required: Vec<&str> = required(schema).collect();
            let properties = schema.get("properties").and_then(Value::as_object);
            for (name, child) in object {
                let child_schema = properties.and_then(|p| p.get(name)).unwrap_or(&Value::Null);
                required_placeholders(
                    child,
                    child_schema,
                    &format!("{path}.{name}"),
                    name,
                    required.contains(&name.as_str()),
                    out,
                );
            }
        }
        Value::Array(items) => {
            let item_schema = schema.and_then(|s| s.get("items")).unwrap_or(&Value::Null);
            for (i, item) in items.iter().enumerate() {
                // An item of a required array must carry content too.
                required_placeholders(
                    item,
                    item_schema,
                    &format!("{path}[{i}]"),
                    field,
                    is_required,
                    out,
                );
            }
        }
        _ => {}
    }
}

/// Whether a reply has any string or number, and whether any of them carries content.
#[derive(Default)]
struct Leaves {
    any: bool,
    meaningful: bool,
}

impl Leaves {
    fn visit(&mut self, value: &Value, schema: &Value, field: &str) {
        let schema = schema.as_object();
        let child_schema = |key: &str, name: &str| {
            schema
                .and_then(|s| s.get(key))
                .and_then(|v| {
                    if name.is_empty() {
                        Some(v)
                    } else {
                        v.get(name)
                    }
                })
                .unwrap_or(&Value::Null)
        };
        match value {
            Value::String(text) => {
                self.any = true;
                let listed = child_schema("enum", "")
                    .as_array()
                    .is_some_and(|values| values.contains(value));
                self.meaningful |= listed || !field_lacks_content(field, text);
            }
            Value::Number(n) => {
                self.any = true;
                self.meaningful |= n.as_f64().is_some_and(|f| f != 0.0);
            }
            Value::Bool(_) => {
                self.any = true;
                self.meaningful = true;
            }
            Value::Array(items) => {
                let item_schema = child_schema("items", "");
                items
                    .iter()
                    .for_each(|item| self.visit(item, item_schema, field));
            }
            Value::Object(object) => object.iter().for_each(|(name, child)| {
                self.visit(child, child_schema("properties", name), name)
            }),
            Value::Null => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn summary_schema() -> Value {
        json!({
            "type": "object",
            "required": ["title", "body", "key_points"],
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "key_points": {"type": "array", "items": {"type": "string"}},
                "confidence": {"type": "number"}
            }
        })
    }

    #[test]
    fn accepts_a_good_reply_with_or_without_a_code_fence() {
        let good = r#"{"title":"Kick-off","body":"We agreed.","key_points":["Ship in May"]}"#;
        assert!(parse_structured(good, &summary_schema()).is_ok());
        let fenced = format!("```json\n{good}\n```");
        assert!(parse_structured(&fenced, &summary_schema()).is_ok());
    }

    #[test]
    fn empty_and_non_json_replies_are_errors() {
        let err = parse_structured("  ", &summary_schema()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::EmptyReply);
        let err = parse_structured("Sure! Here is", &summary_schema()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidJson);
    }

    #[test]
    fn schema_mismatches_are_reported() {
        let missing = r#"{"title":"T","body":"B"}"#;
        let err = parse_structured(missing, &summary_schema()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SchemaMismatch);
        assert!(err.detail.contains("key_points"));

        let wrong_type = r#"{"title":"T","body":"B","key_points":"one"}"#;
        let err = parse_structured(wrong_type, &summary_schema()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SchemaMismatch);

        let schema = json!({"type":"object","properties":{"status":{"enum":["open","done"]}}});
        let err = parse_structured(r#"{"status":"maybe"}"#, &schema).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SchemaMismatch);
    }

    #[test]
    fn schema_valid_but_empty_replies_are_degenerate() {
        let empty = r#"{"title":"","body":"   ","key_points":[],"confidence":0.0}"#;
        let err = parse_structured(empty, &summary_schema()).unwrap_err();
        let ErrorKind::Degenerate { fields } = err.kind else {
            panic!("expected degenerate, got {err:?}");
        };
        assert_eq!(fields, ["$.body", "$.title"]);
    }

    #[test]
    fn placeholders_and_garbled_text_are_degenerate() {
        for bad in ["...", "N/A", "<title>", "}}}", "string", "null", "—"] {
            let reply = json!({"title": bad, "body": "Real text", "key_points": ["a point"]});
            let fields = degenerate_fields(&reply, &summary_schema());
            assert_eq!(fields, ["$.title"], "{bad}");
        }
        for bad in ["...", "N/A", "<title>", "}}}", "string", "TODO", "—"] {
            let reply = json!({"title": "A title", "body": bad, "key_points": ["a point"]});
            let fields = degenerate_fields(&reply, &summary_schema());
            assert_eq!(fields, ["$.body"], "{bad}");
        }
        let reply = json!({"title": "T", "body": "B", "key_points": ["ok", ""]});
        assert_eq!(
            degenerate_fields(&reply, &summary_schema()),
            ["$.key_points[1]"]
        );
    }

    #[test]
    fn enum_values_are_never_placeholders() {
        let schema = json!({
            "type": "object",
            "required": ["owner"],
            "properties": {"owner": {"type": "string", "enum": ["none", "me", "others"]}}
        });
        assert!(degenerate_fields(&json!({"owner": "none"}), &schema).is_empty());
    }

    #[test]
    fn nested_required_fields_are_checked() {
        let schema = json!({
            "type": "object",
            "required": ["people"],
            "properties": {"people": {"type": "array", "items": {
                "type": "object",
                "required": ["name", "evidence"],
                "properties": {"name": {"type": "string"}, "evidence": {"type": "string"},
                               "note": {"type": "string"}}
            }}}
        });
        let reply = json!({"people": [
            {"name": "Anna", "evidence": "Anna said so", "note": ""},
            {"name": "", "evidence": "x said"}
        ]});
        assert_eq!(degenerate_fields(&reply, &schema), ["$.people[1].name"]);
    }

    #[test]
    fn all_empty_replies_are_degenerate_even_without_required_fields() {
        let schema = json!({"type": "object"});
        assert_eq!(
            degenerate_fields(&json!({"reason": "", "confidence": 0}), &schema),
            ["$"]
        );
        // Nothing found is a legitimate answer, not a degenerate one.
        assert!(degenerate_fields(&json!({"people": [], "decisions": []}), &schema).is_empty());
        assert!(
            degenerate_fields(&json!({"project": null, "confidence": 0.4}), &schema).is_empty()
        );
    }

    #[test]
    fn a_short_field_must_still_have_content() {
        let schema =
            json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}});
        assert!(parse_structured(r#"{"name":"..."}"#, &schema).is_err());
    }

    #[test]
    fn optional_prose_alone_cannot_be_a_placeholder() {
        let schema = json!({"type":"object","properties":{"body":{"type":"string"}}});
        assert!(parse_structured(r#"{"body":"TODO"}"#, &schema).is_err());
    }

    /// A name can be a word models also use as a placeholder ("Na", "Nil"), never a word
    /// that is not content in any field ("string", "null").
    #[test]
    fn names_may_be_short_words_but_not_schema_words() {
        let schema =
            json!({"type":"object","required":["name"],"properties":{"name":{"type":"string"}}});
        for name in ["Na", "Nil", "Todo", "None", "Text"] {
            assert!(!lacks_content(name), "{name}");
            let reply = json!({"name": name});
            assert!(degenerate_fields(&reply, &schema).is_empty(), "{name}");
        }
        for bad in [
            "string",
            "null",
            "Null",
            "undefined",
            "N/A",
            "placeholder",
            "...",
        ] {
            assert!(lacks_content(bad), "{bad}");
            let reply = json!({"name": bad});
            assert_eq!(degenerate_fields(&reply, &schema), ["$.name"], "{bad}");
        }
    }

    fn people_schema() -> Value {
        json!({
            "type": "object",
            "required": ["people", "actions"],
            "properties": {
                "people": {"type": "array", "items": {
                    "type": "object",
                    "required": ["name", "roles"],
                    "properties": {
                        "name": {"type": "string"},
                        "roles": {"type": "array", "items": {"type": "string"}}
                    }
                }},
                "actions": {"type": ["array", "null"], "items": {"type": "string"}}
            }
        })
    }

    /// A list quoted as a JSON string (#342) is decoded, at any depth, and then checked
    /// as if the model had written it properly.
    #[test]
    fn a_list_written_as_a_json_string_is_decoded_and_checked() {
        let roles = json!(["lead"]).to_string();
        let people = json!([{"name": "Anna", "roles": roles}]).to_string();
        let actions = json!(["Send the plan"]).to_string();
        let reply = json!({"people": people, "actions": actions}).to_string();
        let value = parse_structured(&reply, &people_schema()).unwrap();
        assert_eq!(
            value,
            json!({"people": [{"name": "Anna", "roles": ["lead"]}], "actions": ["Send the plan"]})
        );
        // Decoded, the reply must still match: a wrong item inside is a mismatch.
        let wrong = json!({"people": json!([{"name": "Anna", "roles": [1]}]).to_string(),
                           "actions": []});
        let err = parse_structured(&wrong.to_string(), &people_schema()).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SchemaMismatch);
        assert_eq!(
            err.detail,
            "$.people[0].roles[0]: expected string, got integer"
        );
        // And nothing missing is filled in.
        let missing = json!({"actions": actions}).to_string();
        let err = parse_structured(&missing, &people_schema()).unwrap_err();
        assert_eq!(err.detail, "$.people: missing");
    }

    #[test]
    fn only_a_string_holding_json_of_the_expected_type_is_decoded() {
        // An object where a list is expected stays a string, and a mismatch.
        let object = json!({"people": json!({"name": "Anna"}).to_string(), "actions": []});
        let err = parse_structured(&object.to_string(), &people_schema()).unwrap_err();
        assert_eq!(err.detail, "$.people: expected array, got string");
        // A string that is not JSON stays a mismatch.
        let prose = json!({"people": "Anna and Marco", "actions": []});
        let err = parse_structured(&prose.to_string(), &people_schema()).unwrap_err();
        assert_eq!(err.detail, "$.people: expected array, got string");
        // "null" where null is allowed is not a list: still a string, still refused.
        let null = json!({"people": [], "actions": "null"});
        let err = parse_structured(&null.to_string(), &people_schema()).unwrap_err();
        assert_eq!(err.detail, "$.actions: unexpected string");
        // Where a string is expected, a string that holds JSON is left as it is.
        let schema = json!({"type": "object", "required": ["note"],
                            "properties": {"note": {"type": "string"}}});
        let value = parse_structured(r#"{"note": "[\"a\", \"b\"]"}"#, &schema).unwrap();
        assert_eq!(value, json!({"note": "[\"a\", \"b\"]"}));
    }

    #[test]
    fn a_prompted_reply_skips_braces_in_its_prose() {
        let good = r#"{"title":"Kick-off","body":"We agreed.","key_points":["Ship in May"]}"#;
        let reply =
            format!("Here is the {{title, summary}} you asked for: {good} Anything else {{}}?");
        assert_eq!(prompted_object(&reply), good);
        assert!(parse_structured(prompted_object(&reply), &summary_schema()).is_ok());
    }

    #[test]
    fn a_prompted_top_level_array_is_not_unwrapped() {
        let good = r#"{"title":"Kick-off","body":"We agreed.","key_points":["Ship in May"]}"#;
        for reply in [
            format!("[{good}]"),
            format!("```json\n[{good}, {good}]\n```"),
        ] {
            assert_eq!(prompted_object(&reply), reply);
            let err = parse_structured(prompted_object(&reply), &summary_schema()).unwrap_err();
            assert_eq!(err.kind, ErrorKind::SchemaMismatch, "{reply}");
        }
    }
}
