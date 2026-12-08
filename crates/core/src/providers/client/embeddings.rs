//! The embeddings call (#432, decision N11): `POST {base}/embeddings`, the OpenAI format,
//! one vector per text. Providers are any OpenAI-compatible base URL, so whether one has
//! the endpoint is learned by calling it: a provider without it, or without this model,
//! answers 404 or 405 (`no_embeddings`), and one that will not embed with a chat model
//! answers 400 or 422 (`not_embedding_model`).
//!
//! The texts sent are the user's sources: an error's detail keeps the status only, never
//! the reply's body, which may quote them.

use serde_json::{Value, json};

use super::Client;
use super::reply::parse_usage;
use crate::providers::error::{ErrorKind, ProviderError};

/// Texts sent in one request: providers cap the batch (OpenAI at 2,048 inputs), and a
/// smaller one loses less to a failure.
pub const EMBEDDING_BATCH: usize = 64;

/// The vectors of a reply, in the order of the texts sent: each `data[i].embedding`
/// placed by its `index`. Every text must have one, all of the same length, finite and
/// not all zero.
pub(super) fn parse_embeddings(text: &str, count: usize) -> Result<Vec<Vec<f32>>, ProviderError> {
    let invalid = |detail: &str| ProviderError::new(ErrorKind::InvalidResponse, detail.to_owned());
    let value: Value =
        serde_json::from_str(text).map_err(|_| invalid("the embeddings reply is not JSON"))?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("the embeddings reply has no `data` list"))?;
    let mut vectors: Vec<Option<Vec<f32>>> = vec![None; count];
    for (position, entry) in data.iter().enumerate() {
        let index = entry
            .get("index")
            .and_then(Value::as_u64)
            .map_or(position, |index| index as usize);
        let slot = vectors
            .get_mut(index)
            .ok_or_else(|| invalid("an embedding for a text that was not sent"))?;
        let numbers = entry
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("an embedding that is not a list of numbers"))?;
        let vector: Vec<f32> = numbers
            .iter()
            .map(|n| n.as_f64().map(|n| n as f32))
            .collect::<Option<_>>()
            .ok_or_else(|| invalid("an embedding that is not a list of numbers"))?;
        if vector.is_empty()
            || vector.iter().any(|x| !x.is_finite())
            || vector.iter().all(|x| *x == 0.0)
        {
            return Err(invalid(
                "an embedding that is empty, not finite or all zero",
            ));
        }
        *slot = Some(vector);
    }
    let vectors: Vec<Vec<f32>> = vectors
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| invalid("an embedding is missing"))?;
    if vectors
        .windows(2)
        .any(|pair| pair[0].len() != pair[1].len())
    {
        return Err(invalid("embeddings of different lengths"));
    }
    Ok(vectors)
}

/// An error of the embeddings call, with the codes that say what the user can do, and a
/// detail without the reply's body.
fn embeddings_error(err: ProviderError) -> ProviderError {
    let kind = match err.kind {
        ErrorKind::NotFound => ErrorKind::NoEmbeddings,
        ErrorKind::BadRequest | ErrorKind::ReasoningRejected => ErrorKind::NotEmbeddingModel,
        kind => kind,
    };
    // "HTTP 404: {body}": the status stays, the body goes. A transport error's detail
    // (already without the key) holds no text of the request.
    let detail = match err.detail.split_once(':') {
        Some((status, _)) if status.starts_with("HTTP ") => format!("embeddings: {status}"),
        _ if matches!(kind, ErrorKind::Timeout | ErrorKind::Network) => err.detail,
        _ => "the embeddings call failed".to_owned(),
    };
    ProviderError {
        kind,
        detail,
        ..err
    }
}

impl Client {
    /// The vectors of `texts` by `model`, in their order, in batches of
    /// [`EMBEDDING_BATCH`]. The usage of each reply goes to the usage hook, as a chat's
    /// does, so the budget counts it; the request guard checks the budget before each.
    pub fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>, ProviderError> {
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(EMBEDDING_BATCH) {
            let body = json!({ "model": model, "input": batch });
            let text = self
                .request("embeddings", Some(&body), self.config.timeout)
                .map_err(embeddings_error)?;
            if let (Some(hook), Some(usage)) = (&self.usage_hook, parse_usage(&text)) {
                hook(usage);
            }
            let vectors = parse_embeddings(&text, batch.len()).map_err(|err| self.scrub(err))?;
            if let Some(first) = out.first().map(Vec::len)
                && vectors.first().is_some_and(|v| v.len() != first)
            {
                return Err(ProviderError::new(
                    ErrorKind::InvalidResponse,
                    "embeddings of different lengths",
                ));
            }
            out.extend(vectors);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_come_back_in_the_order_of_the_texts() {
        let reply = r#"{"data": [
            {"index": 1, "embedding": [0.0, 1.0]},
            {"index": 0, "embedding": [1.0, 0.5]}
        ], "usage": {"prompt_tokens": 4, "total_tokens": 4}}"#;
        assert_eq!(
            parse_embeddings(reply, 2).unwrap(),
            vec![vec![1.0, 0.5], vec![0.0, 1.0]]
        );
        // Without indexes, the order of the list.
        let reply = r#"{"data": [{"embedding": [1.0]}, {"embedding": [2.0]}]}"#;
        assert_eq!(
            parse_embeddings(reply, 2).unwrap(),
            vec![vec![1.0], vec![2.0]]
        );
    }

    #[test]
    fn a_reply_that_is_not_one_vector_per_text_is_refused() {
        for reply in [
            "not json",
            r#"{"object": "list"}"#,
            r#"{"data": [{"index": 0, "embedding": [1.0]}]}"#,
            r#"{"data": [{"index": 0, "embedding": [1.0]}, {"index": 5, "embedding": [1.0]}]}"#,
            r#"{"data": [{"index": 0, "embedding": [1.0]}, {"index": 1, "embedding": [1.0, 2.0]}]}"#,
            r#"{"data": [{"index": 0, "embedding": []}, {"index": 1, "embedding": [1.0]}]}"#,
            r#"{"data": [{"index": 0, "embedding": [0.0, 0.0]}, {"index": 1, "embedding": [1.0, 2.0]}]}"#,
            r#"{"data": [{"index": 0, "embedding": "AAAA"}, {"index": 1, "embedding": [1.0]}]}"#,
        ] {
            let err = parse_embeddings(reply, 2).unwrap_err();
            assert_eq!(err.kind, ErrorKind::InvalidResponse, "{reply}");
        }
    }
}
