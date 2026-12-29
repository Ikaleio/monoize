use jiff::{SignedDuration, Timestamp, tz::Offset};

pub(crate) use monoize_core::timestamps::{parse, rfc3339};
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
