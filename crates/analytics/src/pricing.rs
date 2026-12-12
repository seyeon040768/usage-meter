//! Estimated API cost. Subscription plans bill differently; these numbers only show what the
//! same tokens would cost at API rates.
//!
//! Source: Anthropic first-party API prices (per million tokens) as listed by the claude-api
//! reference (cached 2026-11-03). Cache *write* prices are not in that table: they are assumed
//! to be 1.25x the input price (the 5-minute cache rate) and are marked as such in the UI.
//! Models with no cache-read price here are unpriced whenever they have cache reads.

use crate::record::Counts;

const CACHE_WRITE_MULTIPLIER: f64 = 1.25;

struct Price {
    /// Matched as a prefix of the model id, so dated ids (`claude-opus-4-6-20260101`) work too.
    prefix: &'static str,
    input: f64,
    output: f64,
    cache_read: Option<f64>,
}

const PRICES: &[Price] = &[
    Price {
        prefix: "claude-fable-5-2",
        input: 8.0,
        output: 40.0,
        cache_read: Some(0.20),
    },
    Price {
        prefix: "claude-fable-5-1",
        input: 10.0,
        output: 50.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-fable-5",
        input: 10.0,
        output: 50.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-opus-5-5",
        input: 4.0,
        output: 20.0,
        cache_read: Some(0.20),
    },
    Price {
        prefix: "claude-opus-5",
        input: 5.0,
        output: 25.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-opus-4-8",
        input: 5.0,
        output: 25.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-opus-4-7",
        input: 5.0,
        output: 25.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-opus-4-6",
        input: 5.0,
        output: 25.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-sonnet-5-5",
        input: 2.0,
        output: 10.0,
        cache_read: Some(0.10),
    },
    Price {
        prefix: "claude-sonnet-5",
        input: 2.0,
        output: 10.0,
        cache_read: None,
    },
    Price {
        prefix: "claude-sonnet-4-6",
        input: 3.0,
        output: 15.0,
        cache_read: None,
    },
    // Haiku 5.5 is listed for prompts up to 100K tokens; longer prompts cost more and are not
    // distinguished here.
    Price {
        prefix: "claude-haiku-5-5",
        input: 0.10,
        output: 0.50,
        cache_read: None,
    },
    Price {
        prefix: "claude-haiku-4-5",
        input: 1.0,
        output: 5.0,
        cache_read: None,
    },
];

/// Estimated USD for one record, or `None` when the model or its cache-read price is unknown.
pub fn cost_usd(model: &str, counts: &Counts) -> Option<f64> {
    let price = PRICES
        .iter()
        .filter(|p| model.starts_with(p.prefix))
        .max_by_key(|p| p.prefix.len())?;
    let cache_read = if counts.cache_read == 0 {
        0.0
    } else {
        price.cache_read?
    };
    let per_token = |rate: f64, tokens: u64| rate * tokens as f64 / 1_000_000.0;
    Some(
        per_token(price.input, counts.input)
            + per_token(price.output, counts.output)
            + per_token(cache_read, counts.cache_read)
            + per_token(price.input * CACHE_WRITE_MULTIPLIER, counts.cache_write),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_prefix_wins_and_dated_ids_match() {
        let counts = Counts {
            input: 1_000_000,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        };
        assert_eq!(cost_usd("claude-opus-5-5", &counts), Some(4.0));
        assert_eq!(cost_usd("claude-opus-5", &counts), Some(5.0));
        assert_eq!(cost_usd("claude-opus-4-6-20260101", &counts), Some(5.0));
    }

    #[test]
    fn unknown_model_and_unknown_cache_price_are_unpriced() {
        let plain = Counts {
            input: 10,
            output: 10,
            cache_read: 0,
            cache_write: 0,
        };
        assert_eq!(cost_usd("gpt-5.5", &plain), None);
        let cached = Counts {
            cache_read: 5,
            ..plain.clone()
        };
        assert_eq!(cost_usd("claude-haiku-5-5", &cached), None);
        assert!(cost_usd("claude-sonnet-5-5", &cached).is_some());
    }
}
