//! Thin wire and local-time compatibility helpers backed directly by Jiff.
//!
//! Workspace crates use native [`jiff`] types (`Timestamp`, `Zoned`, `SignedDuration`, `civil::*`)
//! directly and call these helpers only for strict RFC 3339 / RFC 2822 wire formatting,
//! strict RFC 3339 parsing, Euclidean Unix timestamp conversion, and DST wall-time resolution.

use jiff::{
    civil,
    fmt::temporal,
    tz::{AmbiguousOffset, Offset, TimeZone},
    Timestamp, Zoned,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SecondsFormat {
    Auto,
    Secs,
    Millis,
}

#[derive(Debug, thiserror::Error)]
pub enum TimestampParseError {
    #[error("expected an RFC 3339 timestamp with a numeric offset or Z")]
    Shape,
    #[error(transparent)]
    Value(#[from] jiff::Error),
}

/// Strictly parses an RFC 3339 timestamp, rejecting compact offsets (`+0100`),
/// bracketed zone annotations (`Z[UTC]`), missing offsets, and trailing dots.
pub fn parse_rfc3339(s: &str) -> Result<(Timestamp, Offset), TimestampParseError> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return Err(TimestampParseError::Shape);
    }
    let mut off = 19;
    if b[off] == b'.' {
        off += 1;
        off += b[off..].iter().take_while(|c| c.is_ascii_digit()).count();
        if off == 20 {
            return Err(TimestampParseError::Shape);
        }
    }
    match &b[off..] {
        [b'Z' | b'z'] => {}
        [b'+' | b'-', h1, h2, b':', m1, m2]
            if [h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit) && (h1 - b'0') * 10 + (h2 - b'0') <= 23 => {}
        _ => return Err(TimestampParseError::Shape),
    }
    let parser = temporal::DateTimeParser::new();
    let pieces = parser.parse_pieces(s)?;
    let instant = parser.parse_timestamp(s)?;
    let offset = pieces.offset().map(|o| o.to_numeric_offset()).unwrap_or(Offset::UTC);
    Ok((instant, offset))
}

/// Formats `ts` at `offset` as RFC 3339 with exact 0/3/6/9-digit fractional precision and explicit
/// offset (or `Z` when `use_z` is true and `offset == Offset::UTC`).
pub fn format_rfc3339(ts: Timestamp, offset: Offset, precision: SecondsFormat, use_z: bool) -> String {
    let zoned = ts.to_zoned(offset.to_time_zone());
    let nano = zoned.subsec_nanosecond();
    let digits = match precision {
        SecondsFormat::Secs => 0,
        SecondsFormat::Millis => 3,
        SecondsFormat::Auto if nano == 0 => 0,
        SecondsFormat::Auto if nano % 1_000_000 == 0 => 3,
        SecondsFormat::Auto if nano % 1_000 == 0 => 6,
        SecondsFormat::Auto => 9,
    };
    let mut s = zoned.strftime("%Y-%m-%dT%H:%M:%S").to_string();
    if digits > 0 {
        let fraction = format!("{nano:09}");
        s.push('.');
        s.push_str(&fraction[..digits]);
    }
    if use_z && offset == Offset::UTC {
        s.push('Z');
    } else {
        s.push_str(&zoned.strftime("%:z").to_string());
    }
    s
}

/// Formats a UTC [`Timestamp`] as RFC 3339.
pub fn format_rfc3339_utc(ts: Timestamp, precision: SecondsFormat, use_z: bool) -> String {
    format_rfc3339(ts, Offset::UTC, precision, use_z)
}

/// Formats a [`Zoned`] instant as RFC 3339 using its offset.
pub fn format_rfc3339_zoned(zoned: &Zoned, precision: SecondsFormat, use_z: bool) -> String {
    format_rfc3339(zoned.timestamp(), zoned.offset(), precision, use_z)
}

/// Formats a [`Zoned`] instant as RFC 2822 with non-padded day-of-month (`%-d`) for mail headers.
pub fn format_rfc2822(zoned: &Zoned) -> String {
    zoned.strftime("%a, %-d %b %Y %H:%M:%S %z").to_string()
}

/// Resolves a civil wall time in `zone`, returning `None` for missing spring-gap times and
/// selecting the earlier occurrence for repeated autumn-fold times.
pub fn resolve_earliest(zone: &TimeZone, dt: civil::DateTime) -> Option<Zoned> {
    let ambiguous = zone.to_ambiguous_zoned(dt);
    match ambiguous.offset() {
        AmbiguousOffset::Gap { .. } => None,
        _ => ambiguous.earlier().ok(),
    }
}

/// Resolves a civil wall time in the system local time zone using [`resolve_earliest`].
pub fn resolve_local_earliest(dt: civil::DateTime) -> Option<Zoned> {
    resolve_earliest(&TimeZone::system(), dt)
}

/// Whole Unix seconds using Euclidean floor division (preserving pre-epoch negative semantics).
pub fn unix_seconds(ts: Timestamp) -> i64 {
    ts.as_nanosecond().div_euclid(1_000_000_000) as i64
}

/// Whole Unix milliseconds using Euclidean floor division (preserving pre-epoch negative semantics).
pub fn unix_millis(ts: Timestamp) -> i64 {
    ts.as_nanosecond().div_euclid(1_000_000) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{
        fmt::{rfc2822, strtime},
        SignedDuration,
    };
    use std::time::Duration as StdDuration;

    #[test]
    fn existing_wire_timestamps_keep_their_spelling_and_instant() {
        for s in [
            "2026-11-26T14:23:59+01:00",
            "2026-11-26T14:23:59.123+05:30",
            "2026-11-26T14:23:59.123400-03:30",
            "2026-11-26T14:23:59.123456700+00:00",
        ] {
            let (ts, offset) = parse_rfc3339(s).unwrap();
            assert_eq!(format_rfc3339(ts, offset, SecondsFormat::Auto, false), s);
        }
        let (d, _) = parse_rfc3339("2026-11-26T14:23:59.009800+01:00").unwrap();
        assert_eq!(format_rfc3339_utc(d, SecondsFormat::Millis, true), "2026-11-26T13:23:59.009Z");
        assert_eq!(format_rfc3339_utc(d, SecondsFormat::Secs, true), "2026-11-26T13:23:59Z");
        let (same, _) = parse_rfc3339("2026-11-26T13:23:59.009800Z").unwrap();
        assert_eq!(same, d);
        assert!(parse_rfc3339("not a timestamp").is_err());
        for invalid in [
            "2026-11-26T13:23:59",
            "2026-11-26T13:23:59+0100",
            "2026-11-26T13:23:59+24:00",
            "2026-11-26T13:23:59Z[UTC]",
            "2026-11-26T13:23:59.Z",
        ] {
            assert!(parse_rfc3339(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn unix_epoch_and_expiry_boundaries_are_unchanged() {
        let (epoch, _) = parse_rfc3339("1970-01-01T00:00:00Z").unwrap();
        let (before, _) = parse_rfc3339("1969-12-31T23:59:59.999999999Z").unwrap();
        assert_eq!((unix_seconds(before), unix_millis(before)), (-1, -1));
        assert!(before < epoch);
        assert!(StdDuration::try_from(before.duration_since(epoch)).is_err());
        assert_eq!((epoch + SignedDuration::from_secs(300)).duration_since(epoch).as_secs(), 300);
    }

    #[test]
    fn mail_and_imap_formats_keep_offsets_and_day_of_month() {
        let from_mail = rfc2822::DateTimeParser::new().parse_zoned("Mon, 5 Mar 2029 09:00:00 +0130").unwrap();
        let from_imap = strtime::parse("%d-%b-%Y %H:%M:%S %z", "05-Mar-2029 09:00:00 +0130").unwrap().to_zoned().unwrap();
        assert_eq!(from_mail.timestamp(), from_imap.timestamp());
        assert_eq!(format_rfc2822(&from_mail), "Mon, 5 Mar 2029 09:00:00 +0130");
        assert_eq!(format_rfc3339_utc(from_mail.timestamp(), SecondsFormat::Auto, false), "2029-03-05T07:30:00+00:00");
    }

    #[test]
    fn local_gap_is_missing_and_fold_chooses_the_earlier_instant() {
        let rome = TimeZone::get("Europe/Rome").unwrap();
        let gap = civil::date(2026, 3, 29).at(2, 30, 0, 0);
        assert!(resolve_earliest(&rome, gap).is_none());
        let fold = civil::date(2026, 10, 25).at(2, 30, 0, 0);
        let resolved = resolve_earliest(&rome, fold).unwrap();
        assert_eq!(format_rfc3339_utc(resolved.timestamp(), SecondsFormat::Auto, false), "2026-10-25T00:30:00+00:00");
    }
}
