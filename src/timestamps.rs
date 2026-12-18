use jiff::{SignedDuration, Timestamp, tz::Offset};

/// Parse an RFC 3339 instant. Jiff's general Temporal parser also accepts
/// compact dates, missing seconds and trailing timezone annotations.
pub(crate) fn parse(value: &str) -> Result<Timestamp, String> {
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    let parsed = OffsetDateTime::parse(value, &Rfc3339).map_err(|error| error.to_string())?;
    Timestamp::from_nanosecond(parsed.unix_timestamp_nanos()).map_err(|error| error.to_string())
}

/// Preserve the existing textual ordering of timestamps in both databases.
/// In particular, `Z` sorts after a decimal point, unlike the stored `+00:00`.
pub(crate) fn rfc3339(at: Timestamp) -> String {
    let precision = match at.subsec_nanosecond() {
        0 => 0,
        n if n % 1_000_000 == 0 => 3,
        n if n % 1_000 == 0 => 6,
        _ => 9,
    };
    format!("{:.*}", precision, at.display_with_offset(Offset::UTC))
}

/// Interpret expiry days as 24-hour periods, independent of civil time changes.
pub(crate) fn expires_after_days(at: Timestamp, days: i64) -> Result<Timestamp, String> {
    days.checked_mul(86_400)
        .and_then(|s| at.checked_add(SignedDuration::from_secs(s)).ok())
        .ok_or_else(|| "expiry timestamp out of range".to_owned())
}

pub(crate) fn day_start(at: Timestamp, offset_minutes: i64) -> Timestamp {
    let offset = SignedDuration::from_mins(offset_minutes);
    let local = at + offset;
    let wall = Offset::UTC.to_datetime(local);
    at - wall.duration_since(wall.start_of_day())
}
