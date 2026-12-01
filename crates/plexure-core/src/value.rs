//! The data types the live view supports, and checking what the user enters.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// A fully supported data type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    Float,
    Int,
    Bool,
    Str,
    /// A `pathlib.Path`, entered as text. Only parameters have it: node results
    /// of this type are not supported, see [`Self::of_result`].
    Path,
}

/// How [`ValueType::Path`] is written in graphs.
pub const PATH: &str = "pathlib.Path";

impl ValueType {
    /// The type named by an annotation, `None` if it is not supported.
    pub fn from_annotation(annotation: &str) -> Option<Self> {
        match annotation {
            "float" => Some(Self::Float),
            "int" => Some(Self::Int),
            "bool" => Some(Self::Bool),
            "str" => Some(Self::Str),
            PATH => Some(Self::Path),
            _ => None,
        }
    }

    /// Like [`Self::from_annotation`], for what a node returns.
    pub fn of_result(annotation: &str) -> Option<Self> {
        Self::from_annotation(annotation).filter(|&ty| ty != Self::Path)
    }

    /// Whether any text is a value, also the empty one.
    pub fn takes_empty(self) -> bool {
        self == Self::Str
    }

    /// Checks text entered for a value of this type and returns it in the form the
    /// Python worker converts with `float(..)`, `int(..)` and so on. `Err` says
    /// what is wrong.
    pub fn parse(self, text: &str) -> Result<String, String> {
        let trimmed = text.trim();
        let ok = match self {
            Self::Str => return Ok(text.to_owned()),
            // `Path("")` would be the current directory, which is not what an
            // empty field says.
            Self::Path if !trimmed.is_empty() => return Ok(text.to_owned()),
            Self::Path => false,
            Self::Float => trimmed.parse::<f64>().is_ok(),
            // Python integers are unbounded, so only check the shape.
            Self::Int => {
                let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }
            Self::Bool => matches!(trimmed, "true" | "false"),
        };
        if ok {
            Ok(trimmed.to_owned())
        } else {
            let name = match self {
                Self::Float => "a float",
                Self::Int => "an int",
                Self::Bool => "a bool",
                Self::Str => "a str",
                Self::Path => "a path",
            };
            Err(format!("`{text}` is not {name}"))
        }
    }
}

/// What can be chosen for a type with a fixed set of values: an `enum.Enum`,
/// `enum.Flag` or `typing.Literal`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    /// The names of the values, all different.
    pub options: Vec<String>,
    /// Any number of options can be chosen together (flags).
    #[serde(default)]
    pub multiple: bool,
}

impl Choices {
    /// The options `text` stands for: one option, or for `multiple` any number of
    /// them separated by `|` (the empty text being none). In the order of
    /// [`Self::options`]; `None` if it names something else.
    pub fn indices(&self, text: &str) -> Option<Vec<u32>> {
        let names: Vec<&str> = match text {
            "" if self.multiple => Vec::new(),
            _ if self.multiple => text.split('|').collect(),
            _ => vec![text],
        };
        let mut indices = names
            .iter()
            .map(|name| {
                let index = self.options.iter().position(|o| o == name)?;
                u32::try_from(index).ok()
            })
            .collect::<Option<Vec<_>>>()?;
        indices.sort_unstable();
        indices.dedup();
        Some(indices)
    }

    /// The text standing for the options at `indices`.
    pub fn text(&self, indices: &[u32]) -> String {
        let names: Vec<&str> = indices
            .iter()
            .filter_map(|&i| self.options.get(i as usize))
            .map(String::as_str)
            .collect();
        names.join("|")
    }
}

/// How the user gives a value of a supported type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    /// Typed in.
    Value(ValueType),
    /// Chosen.
    Choice(&'a Choices),
}

impl Kind<'_> {
    /// Like [`ValueType::parse`].
    pub fn parse(self, text: &str) -> Result<String, String> {
        match self {
            Self::Value(ty) => ty.parse(text),
            Self::Choice(choices) => match choices.indices(text) {
                Some(indices) => Ok(choices.text(&indices)),
                None => Err(format!("`{text}` is not one of the choices")),
            },
        }
    }
}

/// One of the choices of a parameter of a primitive type: what is shown, and the
/// value the function gets, as [`ValueType::parse`] takes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueChoice {
    pub label: String,
    pub value: String,
}

/// What a path may be, for the file picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathType {
    File,
    Directory,
    Both,
}

/// How many values `keep_recent=True` keeps.
pub const DEFAULT_RECENT: u32 = 20;

/// What `Parameter()` may say about its values beyond their type. Numbers are
/// text, as Python's integers are unbounded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// The least an `int` or `float` may be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    /// What the arrows of an `int` or `float` add and subtract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// The least number of characters of a `str`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u64>,
    /// What can be chosen, instead of typing it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<ValueChoice>>,
    /// The value until one is entered, as it would be entered (for choices, the
    /// label).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// What the files of a path may end in, each starting with a dot; empty for
    /// any file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// What a path may be; see [`Self::path_type`] for `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_type: Option<PathType>,
    /// How many of the values used are kept to be picked again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_recent: Option<u32>,
    /// The choices or recent values can be searched.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub enable_search: bool,
    /// What the parameter is for, as Markdown. It limits nothing, but comes and
    /// goes with the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The order of two numbers of type `ty`, as [`ValueType::parse`] takes them;
/// `None` if they have none, such as for NaN.
pub fn compare(ty: ValueType, a: &str, b: &str) -> Option<Ordering> {
    match ty {
        ValueType::Float => {
            let number = |text: &str| text.trim().parse::<f64>().ok();
            number(a)?.partial_cmp(&number(b)?)
        }
        ValueType::Int => {
            // Whether it is negative, and its digits.
            fn parts(text: &str) -> (bool, &str) {
                let text = text.trim();
                let negative = text.starts_with('-');
                let digits = text.trim_start_matches(['+', '-']).trim_start_matches('0');
                (negative && !digits.is_empty(), digits)
            }
            let ((negative_a, a), (negative_b, b)) = (parts(a), parts(b));
            let size = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            Some(match (negative_a, negative_b) {
                (false, false) => size,
                (true, true) => size.reverse(),
                (false, true) => Ordering::Greater,
                (true, false) => Ordering::Less,
            })
        }
        ValueType::Bool | ValueType::Str | ValueType::Path => None,
    }
}

/// The digits after the point of a number written without an exponent.
fn decimals(text: &str) -> Option<usize> {
    let plain = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'));
    plain.then(|| text.split_once('.').map_or(0, |(_, after)| after.len()))
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("limits are always serializable")
    }

    /// The labels of the choices, if there are choices.
    pub fn labels(&self) -> Option<Choices> {
        let choices = self.choices.as_ref()?;
        Some(Choices {
            options: choices.iter().map(|c| c.label.clone()).collect(),
            multiple: false,
        })
    }

    /// Like [`Kind::parse`], also refusing what the limits do not allow.
    pub fn parse(&self, kind: Kind<'_>, text: &str) -> Result<String, String> {
        if let Some(choices) = &self.choices {
            return match choices.iter().any(|c| c.label == text) {
                true => Ok(text.to_owned()),
                false => Err(format!("`{text}` is not one of the choices")),
            };
        }
        let text = kind.parse(text)?;
        let Kind::Value(ty) = kind else {
            return Ok(text);
        };
        // Whether it exists is not asked: it may be a file still to be written.
        // Where directories will do, their names say nothing.
        if ty == ValueType::Path
            && self.path_type() == PathType::File
            && !self.has_extension(&text)
        {
            return Err(format!(
                "`{text}` does not end in {}",
                self.extensions.join(" or ")
            ));
        }
        if ty == ValueType::Str {
            let length = text.chars().count() as u64;
            if let Some(min) = self.min_length.filter(|&min| length < min) {
                return Err(format!("it needs at least {min} characters, not {length}"));
            }
            if let Some(max) = self.max_length.filter(|&max| length > max) {
                return Err(format!("it can have {max} characters at most, not {length}"));
            }
        }
        // NaN has no order, so is refused where there are limits.
        if let Some(min) = &self.min
            && !matches!(compare(ty, &text, min), Some(Ordering::Greater | Ordering::Equal))
        {
            return Err(format!("`{text}` is not at least {min}"));
        }
        if let Some(max) = &self.max
            && !matches!(compare(ty, &text, max), Some(Ordering::Less | Ordering::Equal))
        {
            return Err(format!("`{text}` is not at most {max}"));
        }
        Ok(text)
    }

    /// What a function gets for entered `text`, whether or not it is within the
    /// limits: the value of a chosen label, else the text. `None` if it stands
    /// for nothing.
    pub fn value(&self, kind: Kind<'_>, text: &str) -> Option<String> {
        match &self.choices {
            Some(choices) => {
                let choice = choices.iter().find(|c| c.label == text)?;
                Some(choice.value.clone())
            }
            None => kind.parse(text).ok().map(|_| text.to_owned()),
        }
    }

    /// What is to be entered for the value `value` (of a Python default).
    pub fn entry(&self, ty: ValueType, value: &str) -> Option<String> {
        let Some(choices) = &self.choices else {
            return Some(value.to_owned());
        };
        let same = |other: &str| match ty {
            ValueType::Float | ValueType::Int => compare(ty, other, value) == Some(Ordering::Equal),
            ValueType::Bool | ValueType::Str | ValueType::Path => other == value,
        };
        let choice = choices.iter().find(|c| same(&c.value))?;
        Some(choice.label.clone())
    }

    /// What a path may be: what was said, else only files where their
    /// extensions are.
    pub fn path_type(&self) -> PathType {
        let unsaid = match self.extensions.is_empty() {
            true => PathType::Both,
            false => PathType::File,
        };
        self.path_type.unwrap_or(unsaid)
    }

    /// Whether the name of the file at `path` ends as one of the extensions, in
    /// whatever case; every one does if there are none.
    pub fn has_extension(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
        self.extensions.is_empty()
            || self.extensions.iter().any(|extension| {
                let extension = extension.to_lowercase();
                name.len() > extension.len() && name.ends_with(&extension)
            })
    }

    /// The limits in words, if there are any.
    pub fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        let said = |name: &str, value: &Option<String>| {
            value.as_ref().map(|v| format!("{name} {v}"))
        };
        parts.extend(said("min", &self.min));
        parts.extend(said("max", &self.max));
        parts.extend(said("step", &self.step));
        parts.extend(self.min_length.map(|n| format!("at least {n} characters")));
        parts.extend(self.max_length.map(|n| format!("at most {n} characters")));
        match self.path_type {
            Some(PathType::File) => parts.push("a file".to_owned()),
            Some(PathType::Directory) => parts.push("a directory".to_owned()),
            Some(PathType::Both) | None => {}
        }
        if !self.extensions.is_empty() {
            parts.push(format!("ending in {}", self.extensions.join(" or ")));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// The number an arrow turns `from` into: one step up or down, but not beyond
    /// the limits. Without a number to start from, the limit the arrow points
    /// away from, else zero (or what is nearest). `None` without a step, or for
    /// what cannot be computed.
    pub fn stepped(&self, ty: ValueType, from: Option<&str>, up: bool) -> Option<String> {
        let step = self.step.as_deref()?;
        let from = from
            .map(str::trim)
            .filter(|text| ty.parse(text).is_ok());
        let next = match from {
            None => {
                let start = if up { &self.min } else { &self.max };
                match start {
                    Some(start) => start.clone(),
                    None if ty == ValueType::Float => "0.0".into(),
                    None => "0".into(),
                }
            }
            Some(from) => match ty {
                ValueType::Int => {
                    let number: i128 = from.parse().ok()?;
                    let step: i128 = step.parse().ok()?;
                    let next = if up {
                        number.checked_add(step)
                    } else {
                        number.checked_sub(step)
                    };
                    next?.to_string()
                }
                ValueType::Float => {
                    let number: f64 = from.parse().ok()?;
                    let size: f64 = step.parse().ok()?;
                    let next = if up { number + size } else { number - size };
                    // Rounded as the two are written, so that 0.2 and 0.1 are 0.3.
                    match decimals(from).zip(decimals(step)) {
                        Some((a, b)) if next.is_finite() => format!("{next:.*}", a.max(b)),
                        _ => format!("{next:?}"),
                    }
                }
                ValueType::Bool | ValueType::Str | ValueType::Path => return None,
            },
        };
        let beyond = |limit: &Option<String>, way| {
            let limit = limit.as_ref()?;
            (compare(ty, &next, limit) == Some(way)).then(|| limit.clone())
        };
        Some(
            beyond(&self.min, Ordering::Less)
                .or_else(|| beyond(&self.max, Ordering::Greater))
                .unwrap_or(next),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(min: &str, max: &str, step: &str) -> Limits {
        let given = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        Limits {
            min: given(min),
            max: given(max),
            step: given(step),
            ..Limits::default()
        }
    }

    #[test]
    fn limits_are_inclusive() {
        let int = Kind::Value(ValueType::Int);
        let big = "100000000000000000000000000000000000000000";
        let within = limits("-5", big, "3");
        for text in ["-5", "0", "-0", "+7", "007", big] {
            assert!(within.parse(int, text).is_ok(), "{text}");
        }
        assert!(within.parse(int, "-6").is_err());
        assert!(within.parse(int, &format!("{big}0")).is_err());
        let float = Kind::Value(ValueType::Float);
        let within = limits("0.0", "", "");
        assert!(within.parse(float, "-0.0").is_ok());
        assert!(within.parse(float, "inf").is_ok());
        assert!(within.parse(float, "nan").is_err());
        assert!(within.parse(float, "-1e-9").is_err());
        assert!(Limits::default().parse(float, "nan").is_ok());
        let length = Limits {
            min_length: Some(2),
            max_length: Some(3),
            ..Limits::default()
        };
        let text = Kind::Value(ValueType::Str);
        assert!(length.parse(text, "éé").is_ok());
        assert!(length.parse(text, "é").is_err());
        assert!(length.parse(text, "abcd").is_err());
    }

    #[test]
    fn steps_stop_at_the_limits() {
        let float = ValueType::Float;
        let within = limits("0.0", "1.0", "0.1");
        let up = |from| within.stepped(float, from, true).unwrap();
        let down = |from| within.stepped(float, from, false).unwrap();
        assert_eq!(up(Some("0.2")), "0.3");
        // No snapping to a grid.
        assert_eq!(up(Some("0.25")), "0.35");
        assert_eq!(up(Some("0.95")), "1.0");
        assert_eq!(down(Some("0.05")), "0.0");
        assert_eq!(up(Some("7")), "1.0");
        assert_eq!(up(None), "0.0");
        assert_eq!(down(None), "1.0");
        assert_eq!(up(Some("x")), "0.0");
        let int = ValueType::Int;
        assert_eq!(limits("", "", "5").stepped(int, Some("3"), false), Some("-2".into()));
        assert_eq!(limits("", "", "5").stepped(int, None, true), Some("0".into()));
        assert_eq!(limits("", "", "").stepped(int, Some("3"), true), None);
    }

    #[test]
    fn choices_stand_for_their_values() {
        let choices = Limits {
            choices: Some(vec![ValueChoice {
                label: "Fast".into(),
                value: "0.5".into(),
            }]),
            ..Limits::default()
        };
        let float = Kind::Value(ValueType::Float);
        assert_eq!(choices.parse(float, "Fast"), Ok("Fast".into()));
        assert!(choices.parse(float, "0.5").is_err());
        assert_eq!(choices.value(float, "Fast"), Some("0.5".into()));
        assert_eq!(choices.value(float, "Slow"), None);
        assert_eq!(choices.entry(ValueType::Float, "5e-1"), Some("Fast".into()));
        assert_eq!(choices.entry(ValueType::Float, "1.0"), None);
    }

    #[test]
    fn files_have_extensions() {
        let path = Kind::Value(ValueType::Path);
        let limits = Limits {
            extensions: vec![".csv".into(), ".tar.gz".into()],
            ..Limits::default()
        };
        assert_eq!(limits.path_type(), PathType::File);
        assert!(limits.parse(path, "a/b.CSV").is_ok());
        assert!(limits.parse(path, "b.tar.gz").is_ok());
        assert!(limits.parse(path, "b.gz").is_err());
        // A name which is all extension is a hidden file without one.
        assert!(limits.parse(path, "a/.csv").is_err());
        assert!(limits.parse(path, "a.csv/b").is_err());
        let both = Limits {
            path_type: Some(PathType::Both),
            ..limits
        };
        assert!(both.parse(path, "a/directory").is_ok());
        assert_eq!(Limits::default().path_type(), PathType::Both);
        assert!(path.parse(" ").is_err());
        assert_eq!(ValueType::from_annotation(PATH), Some(ValueType::Path));
        assert_eq!(ValueType::of_result(PATH), None);
    }

    #[test]
    fn parses_by_type() {
        assert_eq!(ValueType::Float.parse(" 1e3 "), Ok("1e3".into()));
        assert!(ValueType::Float.parse("abc").is_err());
        assert!(ValueType::Float.parse("").is_err());
        assert_eq!(
            ValueType::Int.parse("-123456789012345678901234567890"),
            Ok("-123456789012345678901234567890".into())
        );
        assert!(ValueType::Int.parse("1.5").is_err());
        assert!(ValueType::Int.parse("-").is_err());
        assert_eq!(ValueType::Bool.parse("true"), Ok("true".into()));
        assert!(ValueType::Bool.parse("yes").is_err());
        assert_eq!(ValueType::Str.parse(" a "), Ok(" a ".into()));
        assert_eq!(ValueType::from_annotation("list[int]"), None);
    }

    #[test]
    fn parses_choices() {
        let mut choices = Choices {
            options: vec!["R".into(), "W".into(), "a|b".into()],
            multiple: false,
        };
        assert_eq!(Kind::Choice(&choices).parse("a|b"), Ok("a|b".into()));
        assert!(Kind::Choice(&choices).parse("").is_err());
        assert!(Kind::Choice(&choices).parse("X").is_err());
        choices.multiple = true;
        assert_eq!(Kind::Choice(&choices).parse(""), Ok("".into()));
        assert_eq!(Kind::Choice(&choices).parse("W|R|W"), Ok("R|W".into()));
        assert_eq!(choices.indices("W|R"), Some(vec![0, 1]));
        assert!(Kind::Choice(&choices).parse("R|X").is_err());
    }
}
