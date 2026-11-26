//! The data types the live view supports, and checking what the user enters.

use serde::{Deserialize, Serialize};

/// A fully supported data type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    Float,
    Int,
    Bool,
    Str,
}

impl ValueType {
    /// The type named by an annotation, `None` if it is not supported.
    pub fn from_annotation(annotation: &str) -> Option<Self> {
        match annotation {
            "float" => Some(Self::Float),
            "int" => Some(Self::Int),
            "bool" => Some(Self::Bool),
            "str" => Some(Self::Str),
            _ => None,
        }
    }

    /// Checks text entered for a value of this type and returns it in the form the
    /// Python worker converts with `float(..)`, `int(..)` and so on. `Err` says
    /// what is wrong.
    pub fn parse(self, text: &str) -> Result<String, String> {
        let trimmed = text.trim();
        let ok = match self {
            Self::Str => return Ok(text.to_owned()),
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

#[cfg(test)]
mod tests {
    use super::*;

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
