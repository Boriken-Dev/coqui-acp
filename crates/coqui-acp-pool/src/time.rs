//! The two ways a time is said in a refusal. The clock is the caller's: every time is an argument, in Unix seconds.

use alloc::format;
use alloc::string::String;

use coqui_acp_api::guatiao::Timestamp;

/// `in 2 h 10 min`, for a wait of `seconds` (rounded up to the minute; a wait that is over is `in 0 min`).
#[must_use]
pub fn after(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("in {minutes} min"),
        (hours, 0) => format!("in {hours} h"),
        (hours, minutes) => format!("in {hours} h {minutes} min"),
    }
}

/// `2026-11-20 15:04 UTC` for a time in Unix seconds.
#[must_use]
pub fn utc(seconds: i64) -> String {
    // Gregorian dates repeat every 400 years. Reduce to a cycle within Timestamp's
    // range so even seconds outside the years 0000 to 9999 retain their date.
    const CYCLE_SECONDS: i64 = 146_097 * 86_400;
    let at = Timestamp::from_unix(seconds.rem_euclid(CYCLE_SECONDS), 0)
        .expect("one Gregorian cycle from 1970 is representable")
        .to_utc();
    let date = at.date();
    let time = at.time();
    let year = i64::from(date.year()) + seconds.div_euclid(CYCLE_SECONDS) * 400;
    format!(
        "{year:04}-{:02}-{:02} {:02}:{:02} UTC",
        date.month(),
        date.day(),
        time.hour(),
        time.minute()
    )
}
