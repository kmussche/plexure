//! The data types the live view supports, and checking what the user types.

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
}
