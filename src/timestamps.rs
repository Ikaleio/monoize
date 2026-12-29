use jiff::{SignedDuration, Timestamp, tz::Offset};

pub(crate) use monoize_core::timestamps::{expires_after_days, parse, rfc3339};

pub(crate) fn day_start(at: Timestamp, offset_minutes: i64) -> Timestamp {
    let offset = SignedDuration::from_mins(offset_minutes);
    let local = at + offset;
    let wall = Offset::UTC.to_datetime(local);
    at - wall.duration_since(wall.start_of_day())
}
