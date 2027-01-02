//! The notices `agy` ends a turn with when an allowance is used up or its executor fails. The turn ends normally
//! (`end_turn`), so the words are all there is.

use alloc::string::String;

use coqui_acp_api::TurnFailure;
use coqui_acp_api::usage::{LimitHit, infer_limit};

/// What an `agy` turn's message begins with when its executor failed and still ended the turn normally.
pub const FAILURE_PREFIX: &str = "agent executor error:";

/// The mark `agy` may put before it.
const WARNING: char = '\u{26a0}';
/// How its first sentence ends, after what is used up: `Individual quota reached.`, `5-hour third-party usage limit reached.`
const ENDS: [&str; 2] = ["quota reached.", "usage limit reached."];
/// How a sentence that says what to do instead begins.
const ADVICE: [&str; 2] = ["Please ", "Switch to "];
/// The longest what is used up is taken to be, in bytes and in words.
const NAME: (usize, usize) = (48, 4);
/// Words that begin a sentence somebody wrote about a limit, and none of `agy`'s.
const TOLD: [&str; 6] = ["the", "your", "my", "our", "its", "this"];

/// Reads the last message of an `agy` turn as an allowance used up: `Some` when the message is `agy`'s notice and nothing
/// else, so a reply that quotes or discusses the sentence stays a reply.
///
/// The notice is known by its form, since its words differ by allowance and by release: what is used up and that it is
/// reached, what to do instead, and when it resets, the last two when it says them.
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
    let (words, name, mut rest) = ENDS.iter().find_map(|words| {
        said.split_once(words)
            .map(|(name, rest)| (*words, name, rest.trim_start()))
    })?;
    if said.contains('\n') || !is_name(name) {
        return None;
    }
    while ADVICE.iter().any(|begins| rest.starts_with(begins)) {
        rest = rest
            .split_once('.')
            .map_or("", |(_, rest)| rest)
            .trim_start();
    }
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

/// Whether `name` is what `agy` calls an allowance: `Individual `, `Third-party `, `5-hour third-party `.
fn is_name(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    name.len() <= NAME.0
        && name.ends_with(' ')
        && (1..=NAME.1).contains(&words.len())
        && !TOLD.iter().any(|told| words[0].eq_ignore_ascii_case(told))
        && words.iter().all(|word| {
            !word.ends_with('.')
                && word
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.'))
        })
}

/// Reads the last message of an `agy` turn as a failed turn: `Some` when the message is `agy`'s executor error
/// (`agent executor error: ...`) and nothing else, so a reply that quotes or discusses the error stays a reply.
#[must_use]
pub fn failure_notice(said: &str) -> Option<TurnFailure> {
    let said = said.trim();
    let rest = said.strip_prefix(FAILURE_PREFIX)?.trim();
    if rest.is_empty() || said.contains('\n') {
        return None;
    }
    let mut failure = TurnFailure::new(said);
    failure.http_status = http_status_in(rest);
    Some(failure)
}

/// The HTTP status in `Error 400, ...` when the executor error names one.
fn http_status_in(text: &str) -> Option<u16> {
    let mut rest = text;
    while let Some((_, after)) = rest.split_once("Error ") {
        let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
        let trailing = after.as_bytes().get(digits.len());
        if digits.len() == 3
            && trailing.is_none_or(|b| matches!(b, b',' | b' ' | b':' | b';' | b'.' | b')'))
            && let Ok(code) = digits.parse::<u16>()
            && (400..=599).contains(&code)
        {
            return Some(code);
        }
        rest = after;
    }
    None
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use coqui_acp_api::usage::LimitKind;

    use super::{failure_notice, limit_notice};

    #[test]
    fn agys_executor_error_is_a_failure_and_a_reply_quoting_it_is_not() {
        let refused = "agent executor error: generating and executing: Error 400, Message: API key not valid. Please pass a valid API key., Status: INVALID_ARGUMENT, Details: []";
        let failure = failure_notice(refused).expect("a failure");
        assert_eq!(failure.message, refused);
        assert_eq!(failure.http_status, Some(400));

        let wrapped = format!("\n  {refused}\n");
        let failure = failure_notice(&wrapped).expect("trimmed");
        assert_eq!(failure.message, refused);
        assert_eq!(failure.http_status, Some(400));

        let no_status =
            failure_notice("agent executor error: connection refused").expect("a failure");
        assert_eq!(
            no_status.message,
            "agent executor error: connection refused"
        );
        assert_eq!(no_status.http_status, None);

        let forbidden = failure_notice(
            "agent executor error: generating and executing: Error 403, Message: Forbidden",
        )
        .expect("403");
        assert_eq!(forbidden.http_status, Some(403));

        for said in [
            "",
            "agent executor error:",
            "agent executor error:   ",
            "The log says: agent executor error: generating and executing: Error 400, Message: API key not valid.",
            "agent executor error: generating and executing: Error 400, Message: API key not valid.\nI fixed the key.",
            "Individual quota reached. Resets in 3h.",
        ] {
            assert!(failure_notice(said).is_none(), "{said}");
        }
    }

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
            "\n\u{26a0} Third-party quota reached. Please switch to Gemini models or upgrade your subscription to increase your limits. Resets in 162h36m48s.\n",
            "Claude Opus 5.5 quota reached. Resets in 3h.",
            "Weekly third-party quota reached. Switch to Gemini models or wait for your limit to reset.",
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
            "Done. Individual quota reached. Resets in 3h.",
            "The third-party quota reached. Resets in 3h.",
            "Third-party quota reached. Please switch to Gemini models. I did, and the tests pass.",
            "Third-party quota reached.\nI went on with Gemini.",
            "Your 5-hour third-party usage limit reached. Resets in 4h48m41s.",
            "5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. I went on with Gemini.",
        ] {
            assert!(limit_notice(said).is_none(), "{said}");
        }
    }
}
