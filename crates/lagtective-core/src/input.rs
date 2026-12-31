//! Reads settings as people type them. The limits are the same for every front
//! end.

use std::fmt::Display;
use std::ops::RangeInclusive;
use std::str::FromStr;
use std::time::Duration;

use crate::{Family, MAX_PAYLOAD};

const SECONDS: RangeInclusive<f64> = 0.001..=86_400.0;

/// An interval or timeout in seconds. A comma also separates decimals, as it
/// does in many countries.
pub fn parse_seconds(text: &str) -> Result<Duration, String> {
    let (min, max) = (SECONDS.start(), SECONDS.end());
    let seconds = text.trim().replace(',', ".").parse().ok();
    seconds
        .filter(|seconds| SECONDS.contains(seconds))
        .map(Duration::from_secs_f64)
        .ok_or_else(|| format!("must be a number from {min} to {max}"))
}

/// How many probes to send.
pub fn parse_count(text: &str) -> Result<u64, String> {
    whole(text)
        .filter(|count| *count > 0)
        .ok_or_else(|| "must be a whole number, at least 1".to_owned())
}

/// Payload size in bytes.
pub fn parse_size(text: &str) -> Result<usize, String> {
    within(text, 0..=MAX_PAYLOAD)
}

pub fn parse_ttl(text: &str) -> Result<u8, String> {
    within(text, 1..=u8::MAX)
}

fn whole<T: FromStr>(text: &str) -> Option<T> {
    text.trim().parse().ok()
}

fn within<T: FromStr + PartialOrd + Display>(
    text: &str,
    range: RangeInclusive<T>,
) -> Result<T, String> {
    let (min, max) = (range.start(), range.end());
    whole(text)
        .filter(|number| range.contains(number))
        .ok_or_else(|| format!("must be a whole number from {min} to {max}"))
}

/// Hosts that nearly always answer. Two providers, as one of them can have a
/// problem of its own.
pub fn common_hosts(family: Family) -> [&'static str; 2] {
    match family {
        Family::V6 => ["2606:4700:4700::1111", "2001:4860:4860::8888"],
        Family::Any | Family::V4 => ["1.1.1.1", "8.8.8.8"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_have_limits() {
        for (text, ms) in [("1", 1000), (" 0.25 ", 250), ("0,5", 500), ("0.001", 1)] {
            assert_eq!(parse_seconds(text), Ok(Duration::from_millis(ms)), "{text}");
        }
        assert_eq!(parse_seconds("86400"), Ok(Duration::from_secs(86_400)));
        for text in ["", "0", "-1", "86401", "nan", "inf", "1 s", "1.000,5"] {
            let problem = parse_seconds(text).unwrap_err();
            assert_eq!(problem, "must be a number from 0.001 to 86400", "{text}");
        }
    }

    #[test]
    fn whole_numbers_have_limits() {
        assert_eq!(parse_count("20"), Ok(20));
        assert_eq!(parse_size("0"), Ok(0));
        assert_eq!(parse_size("65500"), Ok(65_500));
        assert_eq!(parse_ttl("255"), Ok(255));
        for text in ["", "0", "-1", "1.5"] {
            assert!(parse_count(text).is_err(), "{text}");
            assert!(parse_ttl(text).is_err(), "{text}");
        }
        assert_eq!(
            parse_size("65501").unwrap_err(),
            "must be a whole number from 0 to 65500"
        );
        assert_eq!(
            parse_ttl("256").unwrap_err(),
            "must be a whole number from 1 to 255"
        );
    }
}
