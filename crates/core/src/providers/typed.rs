//! Structured calls whose reply is read as a Rust type.

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{ErrorKind, JsonSchema, Message, OutputLimit, ProviderError, TaskModelClient};

/// A structured reply read as `T`. A reply that matched the schema but is not a `T` fails
/// with `schema_mismatch`, as one that does not match the schema does.
pub fn from_reply<T: DeserializeOwned>(value: Value) -> Result<T, ProviderError> {
    serde_json::from_value(value)
        .map_err(|err| ProviderError::new(ErrorKind::SchemaMismatch, err.to_string()))
}

impl TaskModelClient {
    /// A checked structured completion with the task's model
    /// ([`TaskModelClient::chat_structured_checked`]), its reply read as `T`
    /// ([`from_reply`]). Pass `&|_| Ok(())` for no check of the task's own.
    pub fn ask_typed<T: DeserializeOwned>(
        &self,
        messages: Vec<Message>,
        schema: &JsonSchema,
        max_output_tokens: u32,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<T, ProviderError> {
        self.ask_typed_within(messages, schema, OutputLimit::new(max_output_tokens), check)
    }

    /// [`Self::ask_typed`] with the output limit and raises of `output`: for the halves of
    /// a request whose reply was still cut ([`OutputLimit::for_halves`]).
    pub fn ask_typed_within<T: DeserializeOwned>(
        &self,
        messages: Vec<Message>,
        schema: &JsonSchema,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<T, ProviderError> {
        from_reply(self.ask_value_within(messages, schema, output, check)?)
    }

    /// [`Self::ask_typed_within`], the reply as the checked JSON value.
    pub fn ask_value_within(
        &self,
        messages: Vec<Message>,
        schema: &JsonSchema,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<Value, ProviderError> {
        // The output limit is set by `output` alone, in the client.
        let reply = self.client.chat_structured_within(
            &self.request(messages, None),
            schema,
            self.limits(),
            output,
            check,
        )?;
        Ok(reply.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Reply {
        title: String,
    }

    #[test]
    fn a_reply_of_another_shape_is_a_schema_mismatch() {
        let reply: Reply = from_reply(serde_json::json!({"title": "Kick-off"})).unwrap();
        assert_eq!(reply.title, "Kick-off");
        let err = from_reply::<Reply>(serde_json::json!({"name": "Kick-off"})).unwrap_err();
        assert_eq!(err.kind, ErrorKind::SchemaMismatch);
    }
}
