//! Dates, times and durations in the columns of a table. The worker sends the integer
//! the data keeps (days, nanoseconds since midnight, or counts of the column's unit),
//! the dtype says how to read it, and the formats here write it, exactly.

use super::FloatFormat;
use jiff::tz::TimeZone;
use jiff::{Timestamp, civil};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// The unit of the integers of a datetime or duration column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeUnit {
    /// Only numpy's `datetime64[Y]`.
    Year,
    /// Only numpy's `datetime64[M]`.
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    Milli,
    Micro,
    Nano,
}

impl TimeUnit {
    /// The unit of numpy (`s`, `ms`, `us`, `ns`, `D`, ...) or polars (`ms`, `us`, `ns`).
    /// Units finer than nanoseconds are not supported.
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "Y" => Self::Year,
            "M" => Self::Month,
            "W" => Self::Week,
            "D" => Self::Day,
            "h" => Self::Hour,
            "m" => Self::Minute,
            "s" => Self::Second,
            "ms" => Self::Milli,
            "us" | "µs" => Self::Micro,
            "ns" => Self::Nano,
            _ => return None,
        })
    }

    /// Nanoseconds in a unit, if they are always the same.
    fn nanos(self) -> Option<i128> {
        Some(match self {
            Self::Year | Self::Month => return None,
            Self::Week => 7 * 86_400 * NANOS,
            Self::Day => 86_400 * NANOS,
            Self::Hour => 3_600 * NANOS,
            Self::Minute => 60 * NANOS,
            Self::Second => NANOS,
            Self::Milli => 1_000_000,
            Self::Micro => 1_000,
            Self::Nano => 1,
        })
    }
}

const NANOS: i128 = 1_000_000_000;
const DAY: i128 = 86_400 * NANOS;

/// What a column holds, read from its dtype.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Temporal {
    /// Days since 1970-01-01.
    Date,
    /// Nanoseconds since midnight.
    Time,
    /// Counts of `unit` since the epoch, in UTC, whatever the zone is; without a zone it
    /// is a civil time, taken to be UTC.
    Datetime {
        unit: TimeUnit,
        zone: Option<String>,
    },
    Duration {
        unit: TimeUnit,
    },
}

impl Temporal {
    /// Reads the dtype of polars (`Datetime(time_unit='ns', time_zone='UTC')`, `Date`,
    /// `Time`, `Duration(time_unit='us')`) or numpy (`datetime64[ns]`,
    /// `timedelta64[s]`). `None` for anything else.
    pub fn parse(dtype: &str) -> Option<Self> {
        let dtype = dtype.trim();
        match dtype {
            "Date" => return Some(Self::Date),
            "Time" => return Some(Self::Time),
            _ => {}
        }
        if let Some(unit) = dtype
            .strip_prefix("datetime64[")
            .and_then(|r| r.strip_suffix(']'))
        {
            let unit = TimeUnit::parse(unit)?;
            return Some(Self::Datetime { unit, zone: None });
        }
        if let Some(unit) = dtype
            .strip_prefix("timedelta64[")
            .and_then(|r| r.strip_suffix(']'))
        {
            let unit = TimeUnit::parse(unit)?;
            unit.nanos()?;
            return Some(Self::Duration { unit });
        }
        let quoted = |key: &str| {
            let at = dtype.find(key)? + key.len();
            let rest = dtype[at..].strip_prefix(['\'', '"'])?;
            Some(&rest[..rest.find(['\'', '"'])?])
        };
        if dtype.starts_with("Datetime") {
            let unit = TimeUnit::parse(quoted("time_unit=").unwrap_or("us"))?;
            let zone = quoted("time_zone=").map(str::to_owned);
            return Some(Self::Datetime { unit, zone });
        }
        if dtype.starts_with("Duration") {
            let unit = TimeUnit::parse(quoted("time_unit=").unwrap_or("us"))?;
            return Some(Self::Duration { unit });
        }
        None
    }
}

/// How datetimes are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatetimeFormat {
    /// `2024-03-01 12:34:56.123456` (digits as needed), with the abbreviation of the
    /// zone if there is one.
    #[default]
    Default,
    /// `2024-03-01 12:34:56`
    Seconds,
    /// ISO 8601 / RFC 3339: `2024-03-01T12:34:56.123+01:00`.
    Iso,
    UnixSeconds,
    UnixMillis,
    UnixMicros,
    UnixNanos,
}

impl DatetimeFormat {
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::Seconds,
        Self::Iso,
        Self::UnixSeconds,
        Self::UnixMillis,
        Self::UnixMicros,
        Self::UnixNanos,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Date and time",
            Self::Seconds => "To seconds",
            Self::Iso => "ISO 8601",
            Self::UnixSeconds => "Unix s",
            Self::UnixMillis => "Unix ms",
            Self::UnixMicros => "Unix µs",
            Self::UnixNanos => "Unix ns",
        }
    }
}

/// How dates are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateFormat {
    /// `2024-03-01`
    #[default]
    Default,
    /// `Fri 1 Mar 2024`
    Long,
    UnixDays,
}

impl DateFormat {
    pub const ALL: [Self; 3] = [Self::Default, Self::Long, Self::UnixDays];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "2024-03-01",
            Self::Long => "Fri 1 Mar 2024",
            Self::UnixDays => "Unix days",
        }
    }
}

/// How times of day are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeFormat {
    /// `12:34:56.123456` (digits as needed).
    #[default]
    Default,
    /// `12:34:56`
    Seconds,
    SinceMidnightSeconds,
    SinceMidnightMillis,
    SinceMidnightMicros,
    SinceMidnightNanos,
}

impl TimeFormat {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Seconds,
        Self::SinceMidnightSeconds,
        Self::SinceMidnightMillis,
        Self::SinceMidnightMicros,
        Self::SinceMidnightNanos,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Time of day",
            Self::Seconds => "To seconds",
            Self::SinceMidnightSeconds => "Since midnight s",
            Self::SinceMidnightMillis => "Since midnight ms",
            Self::SinceMidnightMicros => "Since midnight µs",
            Self::SinceMidnightNanos => "Since midnight ns",
        }
    }
}

/// How durations are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationFormat {
    /// `1d 02:03:04.5`
    #[default]
    Default,
    /// `1d 2h 3m 4.5s`
    Words,
    /// `P1DT2H3M4.5S`
    Iso,
    TotalSeconds,
    TotalMillis,
    TotalMicros,
    TotalNanos,
}

impl DurationFormat {
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::Words,
        Self::Iso,
        Self::TotalSeconds,
        Self::TotalMillis,
        Self::TotalMicros,
        Self::TotalNanos,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "1d 02:03:04.5",
            Self::Words => "1d 2h 3m 4.5s",
            Self::Iso => "ISO 8601",
            Self::TotalSeconds => "Total s",
            Self::TotalMillis => "Total ms",
            Self::TotalMicros => "Total µs",
            Self::TotalNanos => "Total ns",
        }
    }
}

/// The zone datetimes with a time zone are shown in. Those without one are
/// civil times, which are never converted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoneChoice {
    /// The zone of the column.
    #[default]
    Data,
    /// That of whoever looks.
    Local,
    Utc,
    /// Another one, by its name in the time zone database.
    Named(String),
}

/// The formats of the temporal columns of a table tab, a choice per kind.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimeFormats {
    pub datetime: DatetimeFormat,
    /// Which zone datetimes with a time zone are shown in.
    pub zone: ZoneChoice,
    pub date: DateFormat,
    pub time: TimeFormat,
    pub duration: DurationFormat,
    /// How many decimals the totals of durations have (at most
    /// [`FloatFormat::MAX_DIGITS`]); `None` as many as they need.
    pub duration_decimals: Option<u8>,
}

impl TimeFormats {
    /// `cell`, the integer the worker sent, written in the chosen format. A cell which
    /// is no integer, or a value out of range, stays as it is.
    /// `local` is the zone of whoever looks.
    pub fn apply<'a>(
        &self,
        temporal: &Temporal,
        cell: &'a str,
        local: &TimeZone,
    ) -> Cow<'a, str> {
        let Ok(value) = cell.trim().parse::<i64>() else {
            return Cow::Borrowed(cell);
        };
        self.write(temporal, value, local)
            .map_or(Cow::Borrowed(cell), Cow::Owned)
    }

    /// Whether the cells are numbers, which are better aligned right.
    pub fn is_numeric(&self, temporal: &Temporal) -> bool {
        match temporal {
            Temporal::Date => self.date == DateFormat::UnixDays,
            Temporal::Time => !matches!(self.time, TimeFormat::Default | TimeFormat::Seconds),
            Temporal::Datetime { .. } => !matches!(
                self.datetime,
                DatetimeFormat::Default | DatetimeFormat::Seconds | DatetimeFormat::Iso
            ),
            Temporal::Duration { .. } => matches!(
                self.duration,
                DurationFormat::TotalSeconds
                    | DurationFormat::TotalMillis
                    | DurationFormat::TotalMicros
                    | DurationFormat::TotalNanos
            ),
        }
    }

    fn write(&self, temporal: &Temporal, value: i64, local: &TimeZone) -> Option<String> {
        let value = i128::from(value);
        match temporal {
            Temporal::Date => self.write_date(value),
            Temporal::Time => self.write_time(value),
            Temporal::Datetime { unit, zone } => {
                let nanos = match unit {
                    TimeUnit::Year | TimeUnit::Month => {
                        let months = if *unit == TimeUnit::Year {
                            value.checked_mul(12)?
                        } else {
                            value
                        };
                        let year = 1970 + months.div_euclid(12);
                        let date = civil::Date::new(
                            i16::try_from(year).ok()?,
                            i8::try_from(months.rem_euclid(12) + 1).ok()?,
                            1,
                        )
                        .ok()?;
                        i128::from(
                            date.to_zoned_datetime(TimeZone::UTC)
                                .ok()?
                                .timestamp()
                                .as_second(),
                        ) * NANOS
                    }
                    _ => value.checked_mul(unit.nanos()?)?,
                };
                self.write_datetime(nanos, zone.as_deref(), local)
            }
            Temporal::Duration { unit } => self.write_duration(value.checked_mul(unit.nanos()?)?),
        }
    }

    fn write_date(&self, days: i128) -> Option<String> {
        if self.date == DateFormat::UnixDays {
            return Some(days.to_string());
        }
        let seconds = i64::try_from(days.checked_mul(86_400)?).ok()?;
        let date = Timestamp::from_second(seconds)
            .ok()?
            .to_zoned_datetime(TimeZone::UTC)
            .date();
        let (year, month, day) = (date.year(), date.month(), date.day());
        Some(match self.date {
            DateFormat::Long => {
                let weekday = WEEKDAYS[usize::from(date.weekday().to_monday_zero_offset() as u8)];
                format!(
                    "{weekday} {day} {} {year}",
                    MONTHS[usize::try_from(month - 1).ok()?]
                )
            }
            _ => format!("{year:04}-{month:02}-{day:02}"),
        })
    }

    fn write_time(&self, nanos: i128) -> Option<String> {
        if !(0..DAY).contains(&nanos) {
            return None;
        }
        Some(match self.time {
            TimeFormat::Default => clock(nanos, true),
            TimeFormat::Seconds => clock(nanos, false),
            TimeFormat::SinceMidnightSeconds => scaled(nanos, NANOS),
            TimeFormat::SinceMidnightMillis => scaled(nanos, 1_000_000),
            TimeFormat::SinceMidnightMicros => scaled(nanos, 1_000),
            TimeFormat::SinceMidnightNanos => nanos.to_string(),
        })
    }

    fn write_datetime(
        &self,
        nanos: i128,
        zone: Option<&str>,
        local: &TimeZone,
    ) -> Option<String> {
        match self.datetime {
            DatetimeFormat::UnixSeconds => return Some(scaled(nanos, NANOS)),
            DatetimeFormat::UnixMillis => return Some(scaled(nanos, 1_000_000)),
            DatetimeFormat::UnixMicros => return Some(scaled(nanos, 1_000)),
            DatetimeFormat::UnixNanos => return Some(nanos.to_string()),
            _ => {}
        }
        let timestamp = Timestamp::from_nanosecond(nanos).ok()?;
        // The zone it is shown in, and whether the zone is told.
        let (tz, told) = match zone {
            Some(name) => {
                let tz = match &self.zone {
                    ZoneChoice::Data => TimeZone::get(name).ok()?,
                    ZoneChoice::Local => local.clone(),
                    ZoneChoice::Utc => TimeZone::UTC,
                    ZoneChoice::Named(other) => TimeZone::get(other).ok()?,
                };
                (tz, true)
            }
            None => (TimeZone::UTC, false),
        };
        let info = tz.to_offset_info(timestamp);
        let local = timestamp.to_zoned_datetime(tz.clone()).datetime();
        let date = format!(
            "{:04}-{:02}-{:02}",
            local.year(),
            local.month(),
            local.day()
        );
        let of_day = nanos.rem_euclid(DAY);
        // The zone's offset moves the time of day.
        let of_day = (of_day + i128::from(info.offset().seconds()) * NANOS).rem_euclid(DAY);
        Some(match self.datetime {
            DatetimeFormat::Iso => {
                let suffix = match (told, info.offset().seconds()) {
                    (false, _) => String::new(),
                    (true, 0) => "Z".to_owned(),
                    (true, s) => {
                        let sign = if s < 0 { '-' } else { '+' };
                        format!("{sign}{:02}:{:02}", s.abs() / 3600, s.abs() % 3600 / 60)
                    }
                };
                format!("{date}T{}{suffix}", clock(of_day, true))
            }
            format => {
                let name = if told {
                    format!(" {}", info.abbreviation())
                } else {
                    String::new()
                };
                format!(
                    "{date} {}{name}",
                    clock(of_day, format == DatetimeFormat::Default)
                )
            }
        })
    }

    fn write_duration(&self, nanos: i128) -> Option<String> {
        let per = match self.duration {
            DurationFormat::TotalSeconds => Some(NANOS),
            DurationFormat::TotalMillis => Some(1_000_000),
            DurationFormat::TotalMicros => Some(1_000),
            DurationFormat::TotalNanos => Some(1),
            _ => None,
        };
        if let Some(per) = per {
            return Some(match self.duration_decimals {
                Some(decimals) => rounded(nanos, per, decimals.min(FloatFormat::MAX_DIGITS)),
                None => scaled(nanos, per),
            });
        }
        let sign = if nanos < 0 { "-" } else { "" };
        let abs = nanos.abs();
        let (days, rest) = (abs / DAY, abs % DAY);
        let (hours, minutes) = (rest / (3_600 * NANOS), rest / (60 * NANOS) % 60);
        let seconds = fraction(rest % (60 * NANOS));
        // `seconds` is "s" or "s.fraction".
        Some(match self.duration {
            DurationFormat::Words => {
                let mut parts = Vec::new();
                for (n, unit) in [(days, "d"), (hours, "h"), (minutes, "m")] {
                    if n > 0 {
                        parts.push(format!("{n}{unit}"));
                    }
                }
                if rest % (60 * NANOS) > 0 || parts.is_empty() {
                    parts.push(format!("{seconds}s"));
                }
                format!("{sign}{}", parts.join(" "))
            }
            DurationFormat::Iso => {
                let mut text = format!("{sign}P");
                if days > 0 {
                    text += &format!("{days}D");
                }
                let time = (hours > 0, minutes > 0, rest % (60 * NANOS) > 0);
                if time != (false, false, false) || days == 0 {
                    text.push('T');
                    if time.0 {
                        text += &format!("{hours}H");
                    }
                    if time.1 {
                        text += &format!("{minutes}M");
                    }
                    if time.2 || time == (false, false, false) {
                        text += &format!("{seconds}S");
                    }
                }
                text
            }
            _ => {
                let days = if days > 0 {
                    format!("{days}d ")
                } else {
                    String::new()
                };
                format!("{sign}{days}{hours:02}:{minutes:02}:{}", pad(&seconds))
            }
        })
    }
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A number of nanoseconds below a minute as seconds, with the fraction as needed.
fn fraction(nanos: i128) -> String {
    let whole = nanos / NANOS;
    let frac = nanos % NANOS;
    if frac == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", format!("{frac:09}").trim_end_matches('0'))
    }
}

/// Seconds like "4.5" as "04.5".
fn pad(seconds: &str) -> String {
    if seconds.find('.').unwrap_or(seconds.len()) < 2 {
        format!("0{seconds}")
    } else {
        seconds.to_owned()
    }
}

/// `12:34:56`, with `.fraction` as needed if `fractional`; `nanos` is of one day.
fn clock(nanos: i128, fractional: bool) -> String {
    let seconds = if fractional {
        fraction(nanos % (60 * NANOS))
    } else {
        ((nanos % (60 * NANOS)) / NANOS).to_string()
    };
    format!(
        "{:02}:{:02}:{}",
        nanos / (3_600 * NANOS),
        nanos / (60 * NANOS) % 60,
        pad(&seconds)
    )
}

/// `nanos` in units of `per` nanoseconds with `decimals` decimals, halves away
/// from zero.
fn rounded(nanos: i128, per: i128, decimals: u8) -> String {
    let abs = nanos.unsigned_abs();
    let per = per.unsigned_abs();
    let scale = 10_u128.pow(decimals.into());
    let (mut whole, rest) = (abs / per, abs % per);
    let mut part = (rest * scale * 2 + per) / (per * 2);
    if part == scale {
        (whole, part) = (whole + 1, 0);
    }
    // What rounds to zero has no sign.
    let sign = if nanos < 0 && (whole, part) != (0, 0) {
        "-"
    } else {
        ""
    };
    match usize::from(decimals) {
        0 => format!("{sign}{whole}"),
        width => format!("{sign}{whole}.{part:0width$}"),
    }
}

/// `nanos / per` as an exact decimal, the fraction as needed.
fn scaled(nanos: i128, per: i128) -> String {
    let sign = if nanos < 0 { "-" } else { "" };
    let abs = nanos.abs();
    let (whole, rest) = (abs / per, abs % per);
    if rest == 0 {
        return format!("{sign}{whole}");
    }
    let digits = per.ilog10() as usize;
    let frac = format!("{rest:0digits$}");
    format!("{sign}{whole}.{}", frac.trim_end_matches('0'))
}
