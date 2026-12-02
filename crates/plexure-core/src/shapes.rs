//! Shapes drawn on images (overlays), in image pixels: (0, 0) is the top left
//! corner of the first pixel. The Python classes are in `plexure/_shapes.py`.

use crate::graph::ShapeKind;
use serde::{Deserialize, Serialize};

/// A shape as the worker sends it. The coordinates are finite.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Shape {
    Rectangle {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        #[serde(default)]
        label: Option<String>,
        /// See [`parse_color`].
        #[serde(default)]
        color: Option<String>,
    },
    Point {
        x: f64,
        y: f64,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    /// Closed, without holes: at least three corners.
    Polygon {
        points: Vec<[f64; 2]>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
}

/// The coordinates are never NaN.
impl Eq for Shape {}

/// For shapes without a color, told apart by their labels.
const PALETTE: [[u8; 3]; 8] = [
    [0xff, 0x40, 0x40],
    [0x30, 0xd1, 0x58],
    [0x40, 0x9c, 0xff],
    [0xff, 0xd6, 0x0a],
    [0xda, 0x70, 0xff],
    [0x40, 0xe0, 0xe0],
    [0xff, 0x95, 0x00],
    [0xff, 0x6b, 0xb5],
];

/// The RGBA of a color written as `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` or
/// one of a few CSS names.
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    if let Some(hex) = text.strip_prefix('#') {
        let digits = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<Vec<_>>>()?;
        let mut rgba = [255; 4];
        match digits.len() {
            3 | 4 => {
                for (channel, digit) in rgba.iter_mut().zip(digits) {
                    *channel = digit * 17;
                }
            }
            6 | 8 => {
                for (channel, pair) in rgba.iter_mut().zip(digits.chunks(2)) {
                    *channel = pair[0] * 16 + pair[1];
                }
            }
            _ => return None,
        }
        return Some(rgba);
    }
    let [r, g, b] = match text.to_ascii_lowercase().as_str() {
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "lime" => [0, 255, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "orange" => [255, 165, 0],
        "purple" => [128, 0, 128],
        "pink" => [255, 192, 203],
        "brown" => [165, 42, 42],
        "gray" | "grey" => [128, 128, 128],
        _ => return None,
    };
    Some([r, g, b, 255])
}

impl Shape {
    /// Whether it is what the Python classes allow, as is to be checked of what
    /// a UI sends.
    pub fn validate(&self) -> Result<(), String> {
        let (valid, what) = match self {
            Self::Rectangle { x, y, w, h, .. } => (
                [x, y, w, h].into_iter().all(|n| n.is_finite()) && *w >= 0.0 && *h >= 0.0,
                "rectangle",
            ),
            Self::Point { x, y, .. } => (x.is_finite() && y.is_finite(), "point"),
            Self::Polygon { points, .. } => (
                points.len() >= 3 && points.iter().flatten().all(|n| n.is_finite()),
                "polygon",
            ),
        };
        if !valid {
            return Err(format!("not a {what}"));
        }
        match self.color() {
            Some(color) if parse_color(color).is_none() => {
                Err(format!("unknown color `{color}`"))
            }
            _ => Ok(()),
        }
    }

    /// Which kind of shape it is.
    pub fn kind(&self) -> ShapeKind {
        match self {
            Self::Rectangle { .. } => ShapeKind::Rectangle,
            Self::Point { .. } => ShapeKind::Point,
            Self::Polygon { .. } => ShapeKind::Polygon,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Rectangle { label, .. }
            | Self::Point { label, .. }
            | Self::Polygon { label, .. } => label.as_deref(),
        }
    }

    pub fn color(&self) -> Option<&str> {
        match self {
            Self::Rectangle { color, .. }
            | Self::Point { color, .. }
            | Self::Polygon { color, .. } => color.as_deref(),
        }
    }

    /// Its label and color, to change them.
    pub fn texts_mut(&mut self) -> (&mut Option<String>, &mut Option<String>) {
        match self {
            Self::Rectangle { label, color, .. }
            | Self::Point { label, color, .. }
            | Self::Polygon { label, color, .. } => (label, color),
        }
    }

    /// The RGBA to draw it in: its own color, else one by its label.
    pub fn rgba(&self) -> [u8; 4] {
        self.color().and_then(parse_color).unwrap_or_else(|| {
            // FNV-1a: the same in every build.
            let label = self.label().unwrap_or_default();
            let hash = label.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            });
            let index = if label.is_empty() {
                0
            } else {
                hash as usize % PALETTE.len()
            };
            let [r, g, b] = PALETTE[index];
            [r, g, b, 255]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_hex_or_names() {
        assert_eq!(parse_color("#f00"), Some([255, 0, 0, 255]));
        assert_eq!(parse_color("#102030"), Some([16, 32, 48, 255]));
        assert_eq!(parse_color("#10203040"), Some([16, 32, 48, 64]));
        assert_eq!(parse_color("Red"), Some([255, 0, 0, 255]));
        for bad in ["", "#", "#12", "#ggg", "reddish", "#ééé"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn shapes_are_read_with_or_without_label_and_color() {
        let shape: Shape =
            serde_json::from_str(r#"{"type": "rectangle", "x": 1, "y": 2, "w": 3, "h": 4}"#)
                .unwrap();
        assert_eq!(shape.label(), None);
        assert_eq!(shape.rgba(), [255, 0x40, 0x40, 255]);
    }
}
