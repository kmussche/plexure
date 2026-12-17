//! Data frames, which can only be outputs. Their data stays in the Python worker:
//! a [`TableInfo`] describes one, and a UI fetches just the rows it shows with a
//! [`PageQuery`], so the number of rows does not matter to it.

use crate::graph::NodeId;
use crate::image::{FIGURE, PIL_IMAGE, PLEXURE_IMAGE, PLOTNINE, PLOTNINE_COMPOSE};
use crate::protocol::RunId;
use crate::select::Mark;
use crate::tree::Path;
use crate::value::ValueType;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::Arc;

mod temporal;
pub use temporal::{
    DateFormat, DatetimeFormat, DurationFormat, Temporal, TimeFormat, TimeFormats, TimeUnit,
    ZoneChoice,
};

/// How a return annotation of a Polars data frame appears in the graph.
pub const DATAFRAME: &str = "polars.DataFrame";

/// How return annotations of the data frames of other libraries appear in the
/// graph: pandas, PyArrow, Modin and cuDF (as `ANNOTATIONS` in
/// `plexure/_frames.py`). The worker looks at them through Narwhals.
pub const OTHER_DATAFRAMES: [&str; 4] = [
    "pandas.DataFrame",
    "pyarrow.Table",
    "modin.pandas.DataFrame",
    "cudf.DataFrame",
];

/// Whether `annotation` is of a data frame of some library.
pub fn is_dataframe(annotation: &str) -> bool {
    annotation == DATAFRAME || OTHER_DATAFRAMES.contains(&annotation)
}

/// Whether the live view can show results of nodes annotated to return this.
pub fn is_supported_output(annotation: &str) -> bool {
    is_dataframe(annotation)
        || annotation == PIL_IMAGE
        || annotation == PLEXURE_IMAGE
        || annotation == FIGURE
        || annotation == PLOTNINE
        || annotation == PLOTNINE_COMPOSE
        || crate::plugin::claimed(annotation).is_some()
        || ValueType::from_annotation(annotation).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    /// Name of the Polars data type.
    pub dtype: String,
}

impl Column {
    /// Whether the cells are floating point numbers: Polars `Float32`/`Float64`
    /// (also what stored results of floats are), numpy's floats. Complex numbers
    /// are not.
    pub fn is_float(&self) -> bool {
        matches!(
            self.dtype.as_str(),
            "Float32" | "Float64" | "float16" | "float32" | "float64" | "longdouble" | "float128"
        )
    }
}

impl Column {
    /// Whether the cells are Polars lists or arrays of floats, however deep:
    /// `List(Float64)`, `Array(Float32, shape=(3,))`, `List(List(Float64))`.
    fn is_nested_float(&self) -> bool {
        let mut item = self.dtype.as_str();
        let mut nested = false;
        while let Some(inner) = item
            .strip_prefix("List(")
            .or_else(|| item.strip_prefix("Array("))
        {
            (item, nested) = (inner, true);
        }
        nested
            && ["Float32)", "Float64)", "Float32,", "Float64,"]
                .iter()
                .any(|float| item.starts_with(float))
    }

    /// Whether the float format of a table applies to its cells: those of
    /// floats, and of lists and arrays of floats.
    pub fn has_floats(&self) -> bool {
        self.is_float() || self.is_nested_float()
    }

    /// What the column holds, if dates, times or durations: its cells are then
    /// integers to be written with [`TimeFormats::apply`].
    pub fn temporal(&self) -> Option<Temporal> {
        Temporal::parse(&self.dtype)
    }
}

/// How the floats of a table tab are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FloatFormat {
    /// As the worker wrote them.
    #[default]
    Auto,
    /// This many decimals.
    Fixed(u8),
    /// Scientific notation with this many decimals of the mantissa.
    Scientific(u8),
}

impl FloatFormat {
    /// The most decimals or digits.
    pub const MAX_DIGITS: u8 = 15;

    /// The cell `text` of `column` in this format: the number, or every number
    /// of a list or array of floats.
    pub fn apply_to<'a>(&self, column: &Column, text: &'a str) -> Cow<'a, str> {
        if *self == Self::Auto || !column.has_floats() {
            return Cow::Borrowed(text);
        }
        if column.is_float() {
            return self.apply(text);
        }
        // As the worker wrote it: `str` of a Python list, cut off with `…`.
        let between = |c: char| matches!(c, '[' | ']' | ',' | ' ' | '…');
        let mut written = String::with_capacity(text.len());
        let mut rest = text;
        while !rest.is_empty() {
            let end = rest.find(between).unwrap_or(rest.len());
            let (number, after) = rest.split_at(end);
            // What was cut off is not the number it looks like.
            if after.starts_with('…') {
                written.push_str(number);
            } else {
                written.push_str(&self.apply(number));
            }
            let mut after = after.chars();
            written.extend(after.next());
            rest = after.as_str();
        }
        Cow::Owned(written)
    }

    /// `cell` written in this format. What is no finite number (`nan`, `inf`,
    /// empty or other text) stays as it is.
    pub fn apply<'a>(&self, cell: &'a str) -> Cow<'a, str> {
        let digits = match *self {
            Self::Auto => return Cow::Borrowed(cell),
            Self::Fixed(n) | Self::Scientific(n) => usize::from(n.min(Self::MAX_DIGITS)),
        };
        match cell.trim().parse::<f64>() {
            Ok(x) if x.is_finite() => Cow::Owned(match self {
                Self::Scientific(_) => format!("{x:.digits$e}"),
                _ => format!("{x:.digits$}"),
            }),
            _ => Cow::Borrowed(cell),
        }
    }
}

/// The shape of a data frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    pub rows: u64,
    /// Shared, as a UI clones this while drawing and there can be very many.
    pub columns: Arc<[Column]>,
    /// It is a numpy, torch or jax array: its order is its own, so it is not sorted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub array: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sort {
    /// Index of the column.
    pub column: usize,
    pub descending: bool,
}

/// Asks for rows of the data frame that a run returned.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageQuery {
    pub run: RunId,
    /// Where in the result the data frame is; empty if it is the result.
    #[serde(default)]
    pub path: Path,
    /// Set to ask for the stored results of a `persist` node instead, with the
    /// revision of those as `run` (see [`crate::state::StoredTable`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored: Option<NodeId>,
    /// `None` keeps the order of the data frame. Nulls always sort last.
    pub sort: Option<Sort>,
    /// First row, counted after sorting.
    pub offset: u64,
    /// At most [`MAX_PAGE`] rows are returned.
    pub limit: u32,
    /// The selected row, to be told where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

/// The most rows one query returns.
pub const MAX_PAGE: u32 = 1000;

/// The rows as text, one entry per column; `None` is null.
pub type Rows = Vec<Vec<Option<String>>>;

/// The answer to a [`PageQuery`]: the rows, or why there are none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub query: PageQuery,
    pub rows: Result<Rows, String>,
    /// Where the row of [`PageQuery::mark`] is, counted after sorting.
    #[serde(default)]
    pub marked: Option<u64>,
    /// Of stored results, the rows which the node would not compute now, counted
    /// like [`Self::marked`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outdated: Vec<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::TimeZone;

    #[test]
    fn the_float_format_applies_inside_lists_and_arrays_of_floats() {
        let of = |dtype: &str, cell: &str| {
            let column = Column {
                name: "c".into(),
                dtype: dtype.into(),
            };
            FloatFormat::Fixed(2).apply_to(&column, cell).into_owned()
        };
        assert_eq!(of("List(Float64)", "[0.123456, 2.0]"), "[0.12, 2.00]");
        assert_eq!(of("Array(Float32, shape=(2,))", "[1e-10, -2.0]"), "[0.00, -2.00]");
        assert_eq!(
            of("List(List(Float64))", "[[1.5], [2.5, inf], None, nan]"),
            "[[1.50], [2.50, inf], None, nan]"
        );
        assert_eq!(of("List(Float64)", "[]"), "[]");
        // A number which was cut off stays as it is.
        assert_eq!(of("List(Float64)", "[1.0, 2.34…"), "[1.00, 2.34…");
        for (dtype, cell) in [
            ("List(String)", "['1.5', '2.5']"),
            ("List(Int64)", "[1, 2]"),
            ("Struct({'x': Float64})", "{'x': 1.0}"),
            ("List(Struct({'x': Float64}))", "[{'x': 1.0}]"),
        ] {
            assert_eq!(of(dtype, cell), cell, "{dtype}");
        }
    }

    #[test]
    fn floats_are_written_in_the_chosen_format() {
        let fixed = FloatFormat::Fixed(2);
        assert_eq!(fixed.apply("0.1"), "0.10");
        assert_eq!(fixed.apply("1e-10"), "0.00");
        assert_eq!(FloatFormat::Scientific(3).apply("12345.678"), "1.235e4");
        for same in ["nan", "inf", "-inf", "", "abc"] {
            assert_eq!(fixed.apply(same), same);
            assert_eq!(FloatFormat::Scientific(3).apply(same), same);
        }
        assert_eq!(FloatFormat::Auto.apply("0.1"), "0.1");
        assert_eq!(FloatFormat::Fixed(0).apply("2.5"), "2");
    }

    #[test]
    fn totals_of_durations_have_the_decimals_asked_for() {
        let of = |duration, decimals, dtype: &str, cell: &str| {
            let formats = TimeFormats {
                duration,
                duration_decimals: decimals,
                ..TimeFormats::default()
            };
            written(dtype, formats, cell)
        };
        let s = DurationFormat::TotalSeconds;
        let ms = "Duration(time_unit='ms')";
        assert_eq!(of(s, None, ms, "93784500"), "93784.5");
        assert_eq!(of(s, Some(3), ms, "93784500"), "93784.500");
        assert_eq!(of(s, Some(0), ms, "1500"), "2");
        assert_eq!(of(s, Some(2), ms, "1994"), "1.99");
        assert_eq!(of(s, Some(2), ms, "1995"), "2.00");
        assert_eq!(of(s, Some(2), ms, "-1995"), "-2.00");
        assert_eq!(of(s, Some(2), ms, "-4"), "0.00");
        // Exact, also where a float is not.
        let ns = "timedelta64[ns]";
        let big = "9007199254740993";
        assert_eq!(of(s, Some(9), ns, big), "9007199.254740993");
        assert_eq!(
            of(DurationFormat::TotalNanos, Some(2), ns, big),
            "9007199254740993.00"
        );
        // Only the totals.
        let words = DurationFormat::Words;
        assert_eq!(of(words, Some(3), ms, "1500"), "1.5s");
    }

    fn written(temporal: &str, formats: TimeFormats, cell: &str) -> String {
        formats
            .apply(&Temporal::parse(temporal).unwrap(), cell, &TimeZone::UTC)
            .into_owned()
    }

    #[test]
    fn datetimes_are_written_exactly_in_each_format() {
        let ns = "Datetime(time_unit='ns', time_zone='Europe/Amsterdam')";
        let value = "1709296496123456789";
        let with = |datetime| TimeFormats {
            datetime,
            ..TimeFormats::default()
        };
        let at = |datetime, dtype: &str, cell: &str| written(dtype, with(datetime), cell);
        assert_eq!(
            at(DatetimeFormat::Default, ns, value),
            "2024-03-01 13:34:56.123456789 CET"
        );
        assert_eq!(
            at(DatetimeFormat::Seconds, ns, value),
            "2024-03-01 13:34:56 CET"
        );
        assert_eq!(
            at(DatetimeFormat::Iso, ns, value),
            "2024-03-01T13:34:56.123456789+01:00"
        );
        assert_eq!(
            at(DatetimeFormat::UnixSeconds, ns, value),
            "1709296496.123456789"
        );
        assert_eq!(
            at(DatetimeFormat::UnixMillis, ns, value),
            "1709296496123.456789"
        );
        assert_eq!(
            at(DatetimeFormat::UnixMicros, ns, value),
            "1709296496123456.789"
        );
        assert_eq!(at(DatetimeFormat::UnixNanos, ns, value), value);
        // Summer time.
        assert_eq!(
            at(DatetimeFormat::Default, ns, "1719792000000000000"),
            "2024-07-01 02:00:00 CEST"
        );
        // In UTC, by the toggle and by the zone.
        let utc = TimeFormats {
            zone: ZoneChoice::Utc,
            ..TimeFormats::default()
        };
        assert_eq!(written(ns, utc, value), "2024-03-01 12:34:56.123456789 UTC");
        let own = "Datetime(time_unit='ms', time_zone='UTC')";
        assert_eq!(
            at(DatetimeFormat::Default, own, "1709296496123"),
            "2024-03-01 12:34:56.123 UTC"
        );
        assert_eq!(
            at(DatetimeFormat::Iso, own, "1709296496123"),
            "2024-03-01T12:34:56.123Z"
        );
        // No zone: no abbreviation or offset.
        let naive = "Datetime(time_unit='us', time_zone=None)";
        assert_eq!(
            at(DatetimeFormat::Default, naive, "1709296496123456"),
            "2024-03-01 12:34:56.123456"
        );
        assert_eq!(
            at(DatetimeFormat::Iso, naive, "1709296496000000"),
            "2024-03-01T12:34:56"
        );
        // Before 1970.
        assert_eq!(
            at(DatetimeFormat::Default, "datetime64[s]", "-1"),
            "1969-12-31 23:59:59"
        );
        assert_eq!(
            at(DatetimeFormat::UnixMillis, "datetime64[ns]", "-1500000"),
            "-1.5"
        );
        // numpy's coarse units.
        assert_eq!(
            at(DatetimeFormat::Default, "datetime64[D]", "19783"),
            "2024-03-01 00:00:00"
        );
        assert_eq!(
            at(DatetimeFormat::Default, "datetime64[M]", "650"),
            "2024-03-01 00:00:00"
        );
        assert_eq!(
            at(DatetimeFormat::Default, "datetime64[Y]", "54"),
            "2024-01-01 00:00:00"
        );
    }

    #[test]
    fn datetimes_with_a_zone_are_shown_in_the_one_chosen() {
        let dtype = Temporal::parse("Datetime(time_unit='ms', time_zone='UTC')").unwrap();
        let local = TimeZone::get("Europe/Amsterdam").unwrap();
        let of = |zone, cell: &str| {
            let formats = TimeFormats {
                zone,
                ..TimeFormats::default()
            };
            formats.apply(&dtype, cell, &local).into_owned()
        };
        // Winter and summer time.
        let (march, july) = ("1709296496000", "1719837296000");
        assert_eq!(of(ZoneChoice::Data, march), "2024-03-01 12:34:56 UTC");
        assert_eq!(of(ZoneChoice::Local, march), "2024-03-01 13:34:56 CET");
        assert_eq!(of(ZoneChoice::Local, july), "2024-07-01 14:34:56 CEST");
        let tokyo = ZoneChoice::Named("Asia/Tokyo".into());
        assert_eq!(of(tokyo, march), "2024-03-01 21:34:56 JST");
        let nowhere = ZoneChoice::Named("Nowhere/None".into());
        assert_eq!(of(nowhere, march), march);
        // A civil time is not converted.
        let naive = Temporal::parse("datetime64[ms]").unwrap();
        let formats = TimeFormats {
            zone: ZoneChoice::Local,
            ..TimeFormats::default()
        };
        assert_eq!(formats.apply(&naive, march, &local), "2024-03-01 12:34:56");
    }

    #[test]
    fn dates_times_and_durations_are_written_in_each_format() {
        let date = |date, cell| {
            written(
                "Date",
                TimeFormats {
                    date,
                    ..Default::default()
                },
                cell,
            )
        };
        assert_eq!(date(DateFormat::Default, "19783"), "2024-03-01");
        assert_eq!(date(DateFormat::Long, "19783"), "Fri 1 Mar 2024");
        assert_eq!(date(DateFormat::UnixDays, "19783"), "19783");
        assert_eq!(date(DateFormat::Default, "-1"), "1969-12-31");
        let time = |time, cell| {
            written(
                "Time",
                TimeFormats {
                    time,
                    ..Default::default()
                },
                cell,
            )
        };
        let noon = "45296123456789";
        assert_eq!(time(TimeFormat::Default, noon), "12:34:56.123456789");
        assert_eq!(time(TimeFormat::Default, "45296000000000"), "12:34:56");
        assert_eq!(time(TimeFormat::Seconds, noon), "12:34:56");
        assert_eq!(
            time(TimeFormat::SinceMidnightMillis, noon),
            "45296123.456789"
        );
        assert_eq!(time(TimeFormat::SinceMidnightNanos, noon), noon);
        assert_eq!(time(TimeFormat::Default, "0"), "00:00:00");
        let duration = |duration, dtype, cell| {
            written(
                dtype,
                TimeFormats {
                    duration,
                    ..Default::default()
                },
                cell,
            )
        };
        let d = "Duration(time_unit='ms')";
        let value = "93784500";
        assert_eq!(duration(DurationFormat::Default, d, value), "1d 02:03:04.5");
        assert_eq!(duration(DurationFormat::Words, d, value), "1d 2h 3m 4.5s");
        assert_eq!(duration(DurationFormat::Iso, d, value), "P1DT2H3M4.5S");
        assert_eq!(duration(DurationFormat::TotalSeconds, d, value), "93784.5");
        assert_eq!(
            duration(DurationFormat::TotalMicros, d, value),
            "93784500000"
        );
        assert_eq!(duration(DurationFormat::Default, d, "-1500"), "-00:00:01.5");
        assert_eq!(duration(DurationFormat::Words, d, "0"), "0s");
        assert_eq!(duration(DurationFormat::Iso, d, "0"), "PT0S");
        assert_eq!(duration(DurationFormat::Iso, d, "86400000"), "P1D");
        assert_eq!(
            duration(DurationFormat::Words, "timedelta64[s]", "3600"),
            "1h"
        );
        assert_eq!(
            duration(DurationFormat::Default, "timedelta64[ns]", "1"),
            "00:00:00.000000001"
        );
    }

    #[test]
    fn what_is_no_temporal_value_is_shown_as_it_is() {
        let formats = TimeFormats::default();
        let datetime = "Datetime(time_unit='ns', time_zone='UTC')";
        for (dtype, cell) in [
            (datetime, "abc"),
            (datetime, ""),
            ("Date", "99999999"),
            ("Time", "-5"),
            ("Time", "86400000000000"),
            ("Datetime(time_unit='ns', time_zone='Nowhere/None')", "0"),
        ] {
            assert_eq!(written(dtype, formats.clone(), cell), cell, "{dtype} {cell}");
        }
    }

    #[test]
    fn temporal_columns_are_found_by_their_dtype() {
        let of = |dtype: &str| {
            Column {
                name: "x".into(),
                dtype: dtype.into(),
            }
            .temporal()
        };
        assert_eq!(of("Date"), Some(Temporal::Date));
        assert_eq!(of("Time"), Some(Temporal::Time));
        assert_eq!(
            of("Datetime(time_unit='ns', time_zone='Europe/Amsterdam')"),
            Some(Temporal::Datetime {
                unit: TimeUnit::Nano,
                zone: Some("Europe/Amsterdam".into())
            })
        );
        assert_eq!(
            of("Datetime(time_unit='ms', time_zone=None)"),
            Some(Temporal::Datetime {
                unit: TimeUnit::Milli,
                zone: None
            })
        );
        assert_eq!(
            of("Duration(time_unit='us')"),
            Some(Temporal::Duration {
                unit: TimeUnit::Micro
            })
        );
        assert_eq!(
            of("datetime64[ns]"),
            Some(Temporal::Datetime {
                unit: TimeUnit::Nano,
                zone: None
            })
        );
        assert_eq!(
            of("timedelta64[s]"),
            Some(Temporal::Duration {
                unit: TimeUnit::Second
            })
        );
        for other in [
            "Int64",
            "String",
            "datetime64[ps]",
            "timedelta64[M]",
            "datetime64",
            "Points",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
    }

    #[test]
    fn float_columns_are_found_by_their_dtype() {
        let is = |dtype: &str| {
            Column {
                name: "x".into(),
                dtype: dtype.into(),
            }
            .is_float()
        };
        for float in [
            "Float32",
            "Float64",
            "float16",
            "float32",
            "float64",
            "longdouble",
        ] {
            assert!(is(float), "{float}");
        }
        for other in [
            "Int64",
            "String",
            "Boolean",
            "complex128",
            "uint8",
            "Points",
        ] {
            assert!(!is(other), "{other}");
        }
    }
}
