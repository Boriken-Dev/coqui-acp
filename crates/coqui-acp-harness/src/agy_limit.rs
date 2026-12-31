//! The notice `agy` ends a turn with when an allowance is used up. The turn ends normally, so the words are all there is.

use coqui_acp_api::usage::{LimitHit, infer_limit};

/// The sentence of a login's quota.
const QUOTA_REACHED: &str = "Individual quota reached.";
/// The mark `agy` may put before it.
const WARNING: char = '\u{26a0}';
/// What may follow it, before the reset.
const UPGRADE: &str = "Please upgrade your subscription to increase your limits.";
/// What the notice of one allowance says of it: `5-hour third-party usage limit reached.`
const LIMIT_REACHED: &str = "usage limit reached.";
/// The longest an allowance's name, or what it offers instead, is taken to be, in bytes.
const ALLOWANCE_BYTES: usize = 48;
/// What it may say to do instead, around what it names, before the reset.
const ADVICE: (&str, &str) = ("Switch to ", " or wait for your limit to reset.");

/// Reads the last message of an `agy` turn as an allowance used up: `Some` when the message is `agy`'s notice and nothing
/// else, so a reply that quotes or discusses the sentence stays a reply.
///
/// The hit is inferred, as [`infer_limit`] makes it: `text` is the sentence matched, `retry_after` the length of
/// `Resets in ...` when the notice says one, and `observed_at` 0 for the caller to stamp.
#[must_use]
pub fn limit_notice(said: &str) -> Option<LimitHit> {
    let said = said.trim();
    // The mark, with or without the selector that draws it as an emoji.
    let said = said.strip_prefix(WARNING).map_or(said, |said| {
        said.trim_start_matches('\u{fe0f}').trim_start()
    });
    let (words, rest) = match said.strip_prefix(QUOTA_REACHED) {
        Some(rest) => {
            let rest = rest.trim_start();
            (QUOTA_REACHED, rest.strip_prefix(UPGRADE).unwrap_or(rest))
        }
        None => (LIMIT_REACHED, after_allowance(said)?),
    };
    let rest = rest.trim_start();
    let length = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'd' | b'h' | b'm' | b's'))
    };
    let notice = rest.is_empty()
        || rest
            .strip_prefix("Resets in ")
            .and_then(|rest| rest.strip_suffix('.'))
            .is_some_and(length);
    if !notice {
        return None;
    }
    infer_limit(said, &[words])
}

/// What follows the sentence that one of the login's allowances is used up, and the model it offers instead: the sentence
/// begins with the allowance's length, so a reply that reports it (`The run ended: ...`) does not begin so.
fn after_allowance(said: &str) -> Option<&str> {
    let (allowance, rest) = said.split_once(LIMIT_REACHED)?;
    // One of a length: `5-hour`, `Weekly`, then the models it is of.
    let named = allowance.len() <= ALLOWANCE_BYTES
        && allowance.ends_with(' ')
        && !allowance.contains(['.', ':', '\n', '`', '"'])
        && allowance.split(' ').next().is_some_and(|length| {
            length.ends_with("-hour") || length.eq_ignore_ascii_case("weekly")
        });
    if !named {
        return None;
    }
    let rest = rest.trim_start();
    Some(
        rest.strip_prefix(ADVICE.0)
            .and_then(|rest| rest.split_once(ADVICE.1))
            .filter(|(models, _)| models.len() <= ALLOWANCE_BYTES && !models.contains('\n'))
            .map_or(rest, |(_, rest)| rest),
    )
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use coqui_acp_api::usage::LimitKind;

    use super::limit_notice;

    #[test]
    fn agys_quota_notice_is_a_limit_and_a_reply_that_quotes_it_is_not() {
        let said = "Individual quota reached. Please upgrade your subscription to increase your limits. \
                    Resets in 3h38m15s.";
        let hit = limit_notice(said).expect("a limit");
        assert_eq!(
            hit.retry_after,
            Some(Duration::from_secs(3 * 3600 + 38 * 60 + 15))
        );
        assert_eq!(hit.kind, Some(LimitKind::UsageQuota));

        for said in [
            "Individual quota reached.",
            "Individual quota reached. Resets in 45m.\n",
            "\n\u{26a0} Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h38m4s.\n",
            "\u{26a0}\u{fe0f} Individual quota reached.",
            "\u{26a0} 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 4h48m41s.",
            "Weekly Gemini usage limit reached. Resets in 4d2h.",
        ] {
            assert!(limit_notice(said).is_some(), "{said}");
        }
        for said in [
            "",
            "The log says: Individual quota reached. Resets in 3h.",
            "\u{26a0} The log says: Individual quota reached. Resets in 3h.",
            "Individual quota reached. is what agy prints when the login is used up.",
            "Individual quota reached. Resets in 3h38m15s. I added a test for that line.",
            "Individual quota reached. Resets in a while.",
            "The run ended: 5-hour third-party usage limit reached. Resets in 4h48m41s.",
            "Your 5-hour third-party usage limit reached. Resets in 4h48m41s.",
            "5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. I went on with Gemini.",
        ] {
            assert!(limit_notice(said).is_none(), "{said}");
        }
    }
}
