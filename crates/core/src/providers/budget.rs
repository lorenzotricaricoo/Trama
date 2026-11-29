//! The sizes of a request to a model, shared by every task that calls one: the reply
//! asked for, and the room left for the input. The tuning constants are here, in one
//! place; what is particular to a step (how much of a reply an item takes, how large a
//! part of a source is) stays with the step.

use super::{ErrorKind, ProviderError};
use crate::storage::ModelLimits;

/// Share of the room for input left unused, in percent: token counts are estimates, and a
/// request that turns out too long costs a whole round of calls.
pub const INPUT_RESERVE_PERCENT: u32 = 20;

/// Tokens kept free in a request for the message framing, and for the instruction and
/// schema the client adds to the prompt when a provider refuses JSON schemas. What the
/// request itself holds (system prompt, schema, header, items) is counted apart; a
/// request with more framing of its own keeps more.
pub mod allowance {
    /// A summary request.
    pub const SUMMARY: u32 = 160;
    /// A curator step on a source (assignment, extraction, filter): the part header too.
    pub const CURATOR: u32 = 200;
    /// The linking step: each known and new item is framed on its own.
    pub const LINKING: u32 = 300;
    /// A maintenance request.
    pub const MAINTENANCE: u32 = 200;
    /// A page-writing request.
    pub const PAGE: u32 = 200;
}

/// The context window of a model, in tokens; `limits_unknown` when it is not known.
pub fn context_tokens(limits: ModelLimits) -> Result<u32, ProviderError> {
    limits.context_tokens.ok_or_else(|| {
        ProviderError::new(
            ErrorKind::LimitsUnknown,
            "context window of the model unknown",
        )
    })
}

/// The longest reply to ask for, in tokens: `wanted`, or less when the model's output
/// limit, or a quarter of its context window, is smaller; never 0. `limits_unknown` when
/// the context window is not known.
pub fn output_budget(limits: ModelLimits, wanted: u32) -> Result<u32, ProviderError> {
    let context = context_tokens(limits)?;
    Ok(wanted
        .min(limits.max_output_tokens.unwrap_or(u32::MAX))
        .min(context / 4)
        .max(1))
}

/// The room for input that is used, out of `room`: [`INPUT_RESERVE_PERCENT`] stays free.
pub fn usable_room(room: u32) -> u32 {
    let reserve = u64::from(room) * u64::from(INPUT_RESERVE_PERCENT) / 100;
    room - u32::try_from(reserve).unwrap_or(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(context: Option<u32>, output: Option<u32>) -> ModelLimits {
        ModelLimits {
            context_tokens: context,
            max_output_tokens: output,
        }
    }

    #[test]
    fn the_reply_fits_the_output_limit_and_a_quarter_of_the_context() {
        assert_eq!(
            output_budget(limits(Some(200_000), None), 2048).unwrap(),
            2048
        );
        assert_eq!(
            output_budget(limits(Some(200_000), Some(500)), 2048).unwrap(),
            500
        );
        assert_eq!(
            output_budget(limits(Some(4_000), None), 2048).unwrap(),
            1000
        );
        assert_eq!(output_budget(limits(Some(3), None), 2048).unwrap(), 1);
        let err = output_budget(limits(None, Some(500)), 2048).unwrap_err();
        assert_eq!(err.kind, ErrorKind::LimitsUnknown);
    }

    #[test]
    fn a_fifth_of_the_room_stays_free() {
        assert_eq!(usable_room(1000), 800);
        assert_eq!(usable_room(999), 800);
        assert_eq!(usable_room(0), 0);
        assert_eq!(usable_room(u32::MAX), u32::MAX - u32::MAX / 5);
    }
}
