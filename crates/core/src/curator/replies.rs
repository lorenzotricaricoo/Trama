//! How a run of the curator asks the model, keeping the replies it pays for so that a
//! retry of the same version of the source does not pay for them again (#174).
//!
//! Each request has a key: a hash of the provider (its id and address), the model, the
//! prompt version, the messages and the schema, computed here from what the curator
//! builds, before the client's own format handling. A changed source, provider, model,
//! prompt version, list of projects or of known items makes another key, so it is asked
//! again. A kept reply is checked again before it is used, and asked again if it no
//! longer passes. A reply still cut at the output limit after the client's raises is kept
//! as the limit it was cut at, so a retry goes straight to the halves of the request,
//! unless the request may now reach a larger limit (the model's limit was raised).
//!
//! The job keeps them in the library ([`crate::storage::Library::keep_curation_reply`]),
//! which forgets them once they can no longer serve. They are never logged.

use std::cell::Cell;

use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::prompt::PROMPT_VERSION;
use crate::providers::structured::parse_structured;
use crate::providers::{
    ErrorKind, JsonSchema, Message, MessageRole, OutputLimit, ProviderError, TaskModelClient,
    from_reply,
};
use crate::storage::KeptReply;

/// Where a run keeps the replies it pays for, and finds those kept by an earlier run of
/// the same version that did not finish.
pub trait ReplyStore {
    /// The reply kept under `key`, if any.
    fn get(&self, key: &str) -> Option<KeptReply>;
    /// Keeps `reply` under `key`.
    fn put(&self, key: &str, reply: &KeptReply);
}

/// Keeps nothing: every request is asked.
pub struct NoReplies;

impl ReplyStore for NoReplies {
    fn get(&self, _key: &str) -> Option<KeptReply> {
        None
    }

    fn put(&self, _key: &str, _reply: &KeptReply) {}
}

/// How a run asks the model: the model of the `extraction` task, where the replies are
/// kept, and the count of the requests halved after a reply still cut.
pub struct Asker<'a> {
    pub model: &'a TaskModelClient,
    pub replies: &'a dyn ReplyStore,
    pub halvings: &'a Cell<u32>,
}

impl Asker<'_> {
    /// A structured reply read as `T`: the one kept for this request if it still passes
    /// `check`, otherwise asked to the model within `output`, and kept.
    pub(crate) fn ask<T: DeserializeOwned>(
        &self,
        messages: Vec<Message>,
        schema: &JsonSchema,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<T, ProviderError> {
        let key = reply_key(self.model, &messages, schema);
        match self.replies.get(&key) {
            Some(KeptReply::Reply(text)) => {
                // The client's checks (schema, placeholders), then the curator's.
                let kept = parse_structured(&text, &schema.schema)
                    .ok()
                    .filter(|value| check(value).is_ok())
                    .and_then(|value| from_reply(value).ok());
                if let Some(reply) = kept {
                    return Ok(reply);
                }
            }
            // Unless the request may now go further (the model's limit was raised).
            Some(KeptReply::CutAt(limit))
                if output.highest(&messages, self.model.limits()) <= limit =>
            {
                return Err(ProviderError::new(
                    ErrorKind::Truncated,
                    format!("{CUT_IN_AN_EARLIER_RUN} at {limit} tokens of output"),
                )
                .cut_at(Some(limit)));
            }
            Some(KeptReply::CutAt(_)) | None => {}
        }
        match self.model.ask_value_within(messages, schema, output, check) {
            Ok(value) => {
                self.replies.put(&key, &KeptReply::Reply(value.to_string()));
                from_reply(value)
            }
            Err(err) => {
                if err.kind == ErrorKind::Truncated
                    && let Some(limit) = err.output_limit
                {
                    self.replies.put(&key, &KeptReply::CutAt(limit));
                }
                Err(err)
            }
        }
    }

    /// The output limit for the halves of a request whose reply `err` was still cut, and
    /// one more halving counted, unless the cut was kept by an earlier run, which paid
    /// for it and counted it. The halves of a request whose reply was not the JSON asked
    /// for (#342) keep its output limit and raises: they need less room, not more.
    pub(crate) fn halving(&self, output: OutputLimit, err: &ProviderError) -> OutputLimit {
        if !err.detail.starts_with(CUT_IN_AN_EARLIER_RUN) {
            self.halvings.set(self.halvings.get() + 1);
        }
        if err.kind == ErrorKind::Truncated {
            output.for_halves(err)
        } else {
            output
        }
    }
}

/// How the error for a reply kept as cut starts.
const CUT_IN_AN_EARLIER_RUN: &str = "reply cut in an earlier run";

/// The key of a request: a hash of the provider (its id and address), the model, the
/// prompt version, the messages and the schema.
pub(crate) fn reply_key(
    model: &TaskModelClient,
    messages: &[Message],
    schema: &JsonSchema,
) -> String {
    // The exact bytes hashed need not be JSON: only determinism matters. Hash the field
    // bytes directly (no `json!` value is built) with length-prefixed framing, so two
    // requests share a key exactly when the same fields are byte-for-byte equal, just as
    // the serialized-JSON equality did before.
    let mut hasher = Sha256::new();
    put(&mut hasher, model.provider.id.to_string().as_bytes());
    put(&mut hasher, model.provider.base_url.as_bytes());
    put(&mut hasher, model.model.model_id.as_bytes());
    put(&mut hasher, PROMPT_VERSION.as_bytes());
    for message in messages {
        let role: &[u8] = match message.role {
            MessageRole::System => b"system",
            MessageRole::User => b"user",
            MessageRole::Assistant => b"assistant",
        };
        put(&mut hasher, role);
        put(&mut hasher, message.content.as_bytes());
    }
    put(&mut hasher, schema.name.as_bytes());
    put(&mut hasher, schema.schema.to_string().as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Feeds one length-prefixed, delimited field into `hasher`, so concatenated fields
/// cannot be confused for one another.
fn put(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes().as_slice());
    hasher.update(bytes);
    hasher.update([0u8]);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use crate::providers::{Client, ClientConfig, RetryPolicy};
    use crate::storage::{ModelLimits, ModelPrices, ModelTask, Provider, ProviderModel};

    /// A model nobody answers for: a request to it fails with `network`.
    fn unreachable_model() -> TaskModelClient {
        let provider_id = crate::storage::new_id();
        let config = ClientConfig {
            retry: RetryPolicy {
                max_attempts: 1,
                ..RetryPolicy::default()
            },
            ..ClientConfig::default()
        };
        TaskModelClient {
            task: ModelTask::Extraction,
            provider: Provider {
                id: provider_id,
                name: "Nobody".into(),
                base_url: "http://127.0.0.1:9".into(),
                key_ref: None,
                catalog_fetched_at: None,
                created_at: 0,
                updated_at: 0,
            },
            model: ProviderModel {
                provider_id,
                model_id: "m".into(),
                listed: true,
                catalog: ModelLimits {
                    context_tokens: Some(100_000),
                    max_output_tokens: None,
                },
                overrides: ModelLimits::default(),
                prices: ModelPrices::default(),
                reasoning_effort: None,
                updated_at: 0,
            },
            client: Client::new("http://127.0.0.1:9", None, config),
        }
    }

    /// The same reply for every key, and what was kept.
    struct OneReply {
        reply: Option<KeptReply>,
        kept: RefCell<Vec<KeptReply>>,
    }

    impl ReplyStore for OneReply {
        fn get(&self, _key: &str) -> Option<KeptReply> {
            self.reply.clone()
        }

        fn put(&self, _key: &str, reply: &KeptReply) {
            self.kept.borrow_mut().push(reply.clone());
        }
    }

    fn ask(
        store: &OneReply,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<Value, ProviderError> {
        ask_within(&unreachable_model(), store, OutputLimit::new(100), check)
    }

    fn ask_within(
        model: &TaskModelClient,
        store: &OneReply,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<Value, ProviderError> {
        let asker = Asker {
            model,
            replies: store,
            halvings: &Cell::new(0),
        };
        asker.ask(
            vec![Message::system("s"), Message::user("u")],
            &schema("a"),
            output,
            check,
        )
    }

    #[test]
    fn a_reply_kept_as_cut_below_what_the_request_may_now_reach_is_asked_again() {
        let model = unreachable_model();
        let cut_at = |limit: u32, output: OutputLimit, model: &TaskModelClient| {
            ask_within(
                model,
                &store(Some(KeptReply::CutAt(limit))),
                output,
                &|_| Ok(()),
            )
            .unwrap_err()
            .kind
        };
        // 100 raised twice reaches 400: a reply cut there is cut again.
        assert_eq!(
            cut_at(400, OutputLimit::new(100), &model),
            ErrorKind::Truncated
        );
        // Cut lower than that: the request may now go further, so it is asked.
        assert_eq!(
            cut_at(200, OutputLimit::new(100), &model),
            ErrorKind::Network
        );
        // Halves start at the limit they were cut at, with no raise.
        let halves = OutputLimit::new(100)
            .for_halves(&ProviderError::new(ErrorKind::Truncated, "cut").cut_at(Some(400)));
        assert_eq!(cut_at(400, halves, &model), ErrorKind::Truncated);
        // Cut at the largest output of a model whose limit is unknown, then the user sets
        // a larger one: asked.
        let default = OutputLimit::new(8192);
        assert_eq!(cut_at(16_384, default, &model), ErrorKind::Truncated);
        let mut larger = unreachable_model();
        larger.model.overrides.max_output_tokens = Some(32_768);
        assert_eq!(cut_at(16_384, default, &larger), ErrorKind::Network);
    }

    fn store(reply: Option<KeptReply>) -> OneReply {
        OneReply {
            reply,
            kept: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn a_kept_reply_is_used_only_while_it_passes_the_check() {
        let kept = store(Some(KeptReply::Reply(r#"{"title": "Kick-off"}"#.into())));
        // It passes: no request is made.
        let reply = ask(&kept, &|_| Ok(())).unwrap();
        assert_eq!(reply, json!({"title": "Kick-off"}));
        // It no longer passes: the model is asked (and nobody answers).
        let refuse = |_: &Value| Err(ProviderError::new(ErrorKind::SchemaMismatch, "no"));
        let err = ask(&kept, &refuse).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Network);
        // Not JSON any more: asked too.
        let broken = store(Some(KeptReply::Reply("{".into())));
        assert_eq!(
            ask(&broken, &|_| Ok(())).unwrap_err().kind,
            ErrorKind::Network
        );
        assert!(kept.kept.borrow().is_empty() && broken.kept.borrow().is_empty());
    }

    #[test]
    fn a_halving_reached_through_a_reply_kept_as_cut_is_not_counted_again() {
        let model = unreachable_model();
        let halvings = Cell::new(0);
        let cut = store(Some(KeptReply::CutAt(8192)));
        let asker = Asker {
            model: &model,
            replies: &cut,
            halvings: &halvings,
        };
        let output = OutputLimit::new(100);
        let err = asker
            .ask::<Value>(
                vec![Message::system("s"), Message::user("u")],
                &schema("a"),
                output,
                &|_| Ok(()),
            )
            .unwrap_err();
        // The earlier run counted it; the halves still start at the limit it was cut at.
        assert_eq!(asker.halving(output, &err).tokens, 8192);
        assert_eq!(halvings.get(), 0);
        let fresh = ProviderError::new(ErrorKind::Truncated, "cut").cut_at(Some(400));
        assert_eq!(asker.halving(output, &fresh).tokens, 400);
        assert_eq!(halvings.get(), 1);
    }

    #[test]
    fn a_kept_reply_passes_the_clients_own_checks_too() {
        // Not of the schema (an object): asked.
        let mismatch = store(Some(KeptReply::Reply("[1]".into())));
        assert_eq!(
            ask(&mismatch, &|_| Ok(())).unwrap_err().kind,
            ErrorKind::Network
        );
        // A placeholder where text is due: asked.
        let placeholder = store(Some(KeptReply::Reply(r#"{"title": "lorem ipsum"}"#.into())));
        assert_eq!(
            ask(&placeholder, &|_| Ok(())).unwrap_err().kind,
            ErrorKind::Network
        );
    }

    #[test]
    fn a_reply_kept_as_cut_is_a_truncated_error_at_that_limit() {
        let cut = store(Some(KeptReply::CutAt(8192)));
        let err = ask(&cut, &|_| Ok(())).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Truncated);
        assert_eq!(err.output_limit, Some(8192));
        // Without a kept reply the model is asked, and a failure keeps nothing.
        let none = store(None);
        assert_eq!(
            ask(&none, &|_| Ok(())).unwrap_err().kind,
            ErrorKind::Network
        );
        assert!(none.kept.borrow().is_empty());
    }

    fn schema(name: &str) -> JsonSchema {
        JsonSchema {
            name: name.into(),
            schema: json!({"type": "object"}),
            strict: true,
        }
    }

    #[test]
    fn the_key_changes_with_the_provider_the_model_the_messages_and_the_schema() {
        let model = unreachable_model();
        let messages = vec![Message::system("s"), Message::user("u")];
        let key = reply_key(&model, &messages, &schema("a"));
        assert_eq!(key, reply_key(&model, &messages.clone(), &schema("a")));
        assert_eq!(key.len(), 64);
        let mut other_model = unreachable_model();
        other_model.provider = model.provider.clone();
        other_model.model.model_id = "other".into();
        assert_ne!(key, reply_key(&other_model, &messages, &schema("a")));
        // The same model id on another provider, or at another address.
        let other_provider = unreachable_model();
        assert_ne!(key, reply_key(&other_provider, &messages, &schema("a")));
        let mut moved = unreachable_model();
        moved.provider.id = model.provider.id;
        moved.provider.base_url = "http://127.0.0.1:10".into();
        assert_ne!(key, reply_key(&moved, &messages, &schema("a")));
        assert_ne!(key, reply_key(&model, &messages, &schema("b")));
        let other = vec![Message::system("s"), Message::user("v")];
        assert_ne!(key, reply_key(&model, &other, &schema("a")));
    }
}
