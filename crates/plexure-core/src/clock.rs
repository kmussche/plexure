//! Times of day. Instants travel as milliseconds since the Unix epoch, and are
//! written in the zone of whoever looks.

use jiff::Timestamp;
pub use jiff::tz::TimeZone;

fn write(ms: i64, zone: &TimeZone, format: &str) -> String {
    match Timestamp::from_millisecond(ms) {
        Ok(at) if ms != 0 => at.to_zoned_datetime(zone.clone()).strftime(format).to_string(),
        _ => String::new(),
    }
}

/// The names of the zones of the time zone database, in order.
pub fn zone_names() -> Vec<String> {
    let names = jiff::tz::db().available();
    let mut names: Vec<String> = names.map(|name| name.to_string()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// `13:05:09`; empty for an instant which is not known (`0`).
pub fn time_of_day(ms: i64, zone: &TimeZone) -> String {
    write(ms, zone, "%H:%M:%S")
}

/// `2024-03-01 13:05`; empty for an instant which is not known (`0`).
pub fn date_time(ms: i64, zone: &TimeZone) -> String {
    write(ms, zone, "%Y-%m-%d %H:%M")
}

/// `13:05:09.250`, as log records have it.
pub fn time_of_day_millis(ms: i64, zone: &TimeZone) -> String {
    write(ms, zone, "%H:%M:%S%.3f")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instants_are_written_in_the_zone_given() {
        // 2024-03-01T12:34:56.050Z, winter time in Amsterdam.
        let at = 1_709_296_496_050;
        let amsterdam = TimeZone::get("Europe/Amsterdam").unwrap();
        assert_eq!(time_of_day(at, &TimeZone::UTC), "12:34:56");
        assert_eq!(time_of_day(at, &amsterdam), "13:34:56");
        assert_eq!(time_of_day_millis(at, &amsterdam), "13:34:56.050");
        assert_eq!(time_of_day(0, &amsterdam), "");
    }
}
