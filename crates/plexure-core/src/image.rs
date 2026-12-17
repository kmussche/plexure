//! Images, which can only be outputs: `PIL.Image` objects, and arrays of nodes with
//! an [`ImageSpec`] (the `image` decorator). Like data frames their data stays in
//! the Python worker: an [`ImageInfo`] describes one, and a UI fetches the pixels
//! of the image it shows (one of a batch) with an [`ImageQuery`].

use crate::protocol::RunId;
use crate::shapes::Shape;
use crate::tree::Path;
use serde::{Deserialize, Serialize};

/// How a return annotation of a PIL image appears in the graph.
pub const PIL_IMAGE: &str = "PIL.Image.Image";

/// How a return annotation of a `plexure.Image` appears in the graph.
pub const PLEXURE_IMAGE: &str = "plexure.Image";

/// How a return annotation of a matplotlib figure appears in the graph. Its
/// results are shown as images of the plot.
pub const FIGURE: &str = "matplotlib.figure.Figure";

/// How a return annotation of a plotnine plot appears in the graph. Its results are
/// drawn with matplotlib and shown like figures.
pub const PLOTNINE: &str = "plotnine.ggplot";

/// How a return annotation of a composition of plotnine plots (`p1 | p2`, any
/// subclass of `plotnine.composition.Compose`) appears in the graph. Its results are
/// drawn like those of a plot.
pub const PLOTNINE_COMPOSE: &str = "plotnine.Compose";

/// Which matplotlib backend draws a plot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlotBackend {
    /// Pixels, drawn by the worker.
    #[default]
    Agg,
    /// An SVG document, which the UI draws at whatever size it is viewed.
    Svg,
}

/// A size to draw a plot at, which lays it out again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RenderSize {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// The resolution, in percent of the figure's own dpi: how large text and
    /// lines come out.
    pub dpi_percent: u32,
}

/// How to draw a plot anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlotRender {
    pub backend: PlotBackend,
    /// `None` for the figure's own size.
    #[serde(default)]
    pub size: Option<RenderSize>,
}

/// The sizes a plot can be drawn at, in pixels.
pub const PLOT_SIZES: std::ops::RangeInclusive<u32> = 50..=8192;

/// The size of the plots of the agg backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlotResolution {
    /// The figure's own size, at twice its dpi.
    #[default]
    Figure,
    /// [`PlotSettings::width`] × [`PlotSettings::height`] pixels.
    Fixed,
    /// As large as the plot is shown, to the pixels of the screen.
    PlotArea,
}

/// The layout engine an interactive plot is drawn with, whatever its code set up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlotLayout {
    /// The figure's own.
    #[default]
    AsDrawn,
    Tight,
    Constrained,
}

impl PlotLayout {
    pub const ALL: [Self; 3] = [Self::AsDrawn, Self::Tight, Self::Constrained];

    pub fn label(self) -> &'static str {
        match self {
            Self::AsDrawn => "As drawn",
            Self::Tight => "Tight",
            Self::Constrained => "Constrained",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::AsDrawn
    }
}

/// The aspect of the axes of an interactive plot, whatever its code set up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlotAspect {
    /// The axes' own.
    #[default]
    AsDrawn,
    /// Equal scales, the axes shrinking to a box (as `imshow` does).
    Equal,
    /// Equal scales, the data limits extended to fill the area.
    EqualFill,
    /// The axes stretch to the area.
    Free,
}

impl PlotAspect {
    pub const ALL: [Self; 4] = [Self::AsDrawn, Self::Equal, Self::EqualFill, Self::Free];

    pub fn label(self) -> &'static str {
        match self {
            Self::AsDrawn => "As drawn",
            Self::Equal => "Equal",
            Self::EqualFill => "Equal, filling the area",
            Self::Free => "Free",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::AsDrawn
    }
}

/// How a plot is drawn: as chosen in its tab, or by default for the plots of a
/// node (the `plot` decorator).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotSettings {
    pub backend: PlotBackend,
    pub resolution: PlotResolution,
    /// For [`PlotResolution::Fixed`].
    pub width: u32,
    pub height: u32,
    /// The mouse and keyboard go to matplotlib (see [`crate::interact`]); the
    /// plot is then drawn at the size of its tab, whatever else is chosen. The
    /// default; otherwise it is a picture, drawn as the rest says.
    pub interactive: bool,
    /// For interactive plots only: pictures show what the code draws.
    #[serde(skip_serializing_if = "PlotLayout::is_default")]
    pub layout: PlotLayout,
    #[serde(skip_serializing_if = "PlotAspect::is_default")]
    pub aspect: PlotAspect,
}

impl Default for PlotSettings {
    fn default() -> Self {
        Self {
            backend: PlotBackend::Agg,
            resolution: PlotResolution::Figure,
            width: 1280,
            height: 960,
            interactive: true,
            layout: PlotLayout::AsDrawn,
            aspect: PlotAspect::AsDrawn,
        }
    }
}

impl PlotSettings {
    /// Settings with `backend` (`agg` or `svg`) and either the `resolution`
    /// `figure` or `area`, or a fixed `size`. They describe a picture, so unless
    /// `interactive` says otherwise, a plot is interactive if neither is given.
    pub fn new(
        backend: Option<&str>,
        resolution: Option<&str>,
        size: Option<(i64, i64)>,
        interactive: Option<bool>,
    ) -> Result<Self, String> {
        let picture = backend.is_some() || resolution.is_some() || size.is_some();
        let backend = match backend {
            None | Some("agg") => PlotBackend::Agg,
            Some("svg") => PlotBackend::Svg,
            Some(other) => {
                return Err(format!(
                    "unknown plot backend `{other}`: use `agg` or `svg`"
                ));
            }
        };
        if interactive == Some(true) && picture {
            return Err(
                "an interactive plot is drawn at the size of its tab: `backend` and \
                 `resolution` are for `interactive=False`"
                    .into(),
            );
        }
        let interactive = interactive.unwrap_or(!picture);
        let mut settings = Self {
            backend,
            interactive,
            ..Self::default()
        };
        if backend == PlotBackend::Svg && (resolution.is_some() || size.is_some()) {
            return Err("SVG has no resolution: it is sharp at any zoom".into());
        }
        match (resolution, size) {
            (None | Some("figure"), None) => {}
            (Some("area"), None) => settings.resolution = PlotResolution::PlotArea,
            (None, Some((width, height))) => {
                let side = |n: i64| {
                    u32::try_from(n)
                        .ok()
                        .filter(|n| PLOT_SIZES.contains(n))
                        .ok_or_else(|| {
                            format!(
                                "a plot can be {} to {} pixels wide and high, not {n}",
                                PLOT_SIZES.start(),
                                PLOT_SIZES.end()
                            )
                        })
                };
                settings.resolution = PlotResolution::Fixed;
                settings.width = side(width)?;
                settings.height = side(height)?;
            }
            _ => {
                return Err(
                    "the resolution of a plot is `figure`, `area` or `(width, height)`".into(),
                );
            }
        }
        Ok(settings)
    }
}

/// How to see the arrays a node returns as images.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageSpec {
    /// As written, e.g. `BxHxWx3`.
    pub dims: String,
    /// Which axis of the array counts the images of a batch.
    pub batch: Option<usize>,
    pub height: usize,
    pub width: usize,
    /// Which axis holds the channels; `None` for gray images without one.
    pub channel: Option<usize>,
    pub channels: u32,
    /// The value shown as black; `None` for the minimum of the data type.
    pub vmin: Option<f64>,
    /// The value shown at full intensity; `None` for the maximum of the data type.
    pub vmax: Option<f64>,
}

impl ImageSpec {
    /// Parses `dims`: axis names separated by `x`, being `H` and `W` once each,
    /// optionally `B` (batch) and optionally the number of channels, 1, 3 or 4.
    pub fn new(dims: &str, vmin: Option<f64>, vmax: Option<f64>) -> Result<Self, String> {
        let invalid = |why: &str| {
            Err(format!(
                "invalid image dims `{dims}`: {why} (expected e.g. `HxW`, `HxWx3`, \
                 `BxHxWx4` or `Bx3xHxW`)"
            ))
        };
        let (mut batch, mut height, mut width, mut channel) = (None, None, None, None);
        let mut channels = 1;
        for (i, token) in dims.split('x').enumerate() {
            let slot = match token {
                "B" => &mut batch,
                "H" => &mut height,
                "W" => &mut width,
                "1" | "3" | "4" => {
                    channels = token.parse().expect("a digit");
                    &mut channel
                }
                _ => return invalid(&format!("unknown dimension `{token}`")),
            };
            if slot.replace(i).is_some() {
                return invalid("a dimension is repeated");
            }
        }
        let (Some(height), Some(width)) = (height, width) else {
            return invalid("both `H` and `W` are needed");
        };
        if vmin.into_iter().chain(vmax).any(|v| !v.is_finite()) {
            return Err("vmin and vmax must be finite".into());
        }
        if let (Some(lo), Some(hi)) = (vmin, vmax)
            && lo >= hi
        {
            return Err(format!("vmin ({lo}) must be less than vmax ({hi})"));
        }
        Ok(Self {
            dims: dims.to_owned(),
            batch,
            height,
            width,
            channel,
            channels,
            vmin,
            vmax,
        })
    }
}

/// The images a run returned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageInfo {
    /// The `dims` of the array; `None` for a PIL image.
    #[serde(default)]
    pub dims: Option<String>,
    /// The number of images; `None` if it is not a batch.
    #[serde(default)]
    pub batch: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    /// Name of the data type of the values.
    pub dtype: String,
    /// Anything else worth knowing, such as a conversion.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub vmin: Option<f64>,
    #[serde(default)]
    pub vmax: Option<f64>,
    /// It is a plot: a drawing, whose pixel values mean nothing.
    #[serde(default)]
    pub figure: bool,
    /// The plugin which draws it: there is no picture, only frames, which the
    /// plugin makes sense of. `figure` is set too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ImageInfo {
    /// The values shown as black and as full intensity.
    pub fn range(&self, dtype: Dtype) -> (f64, f64) {
        let (min, max) = dtype.default_range();
        (self.vmin.unwrap_or(min), self.vmax.unwrap_or(max))
    }

    /// Where the pixel at `x`, `y` of image `index` is in the array, e.g.
    /// `[2, 5, 3, :]`; `None` for a PIL image.
    pub fn array_index(&self, index: u64, x: u32, y: u32) -> Option<String> {
        let axes: Vec<String> = self
            .dims
            .as_deref()?
            .split('x')
            .map(|axis| match axis {
                "B" => index.to_string(),
                "H" => y.to_string(),
                "W" => x.to_string(),
                "1" => "0".into(),
                _ => ":".into(),
            })
            .collect();
        Some(format!("[{}]", axes.join(", ")))
    }
}

/// The data type of pixel values as they are sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dtype {
    Bool,
    Uint8,
    Uint16,
    Uint32,
    Uint64,
    Int8,
    Int16,
    Int32,
    Int64,
    Float32,
    Float64,
}

impl Dtype {
    /// Bytes per value.
    pub fn size(self) -> usize {
        match self {
            Self::Bool | Self::Uint8 | Self::Int8 => 1,
            Self::Uint16 | Self::Int16 => 2,
            Self::Uint32 | Self::Int32 | Self::Float32 => 4,
            Self::Uint64 | Self::Int64 | Self::Float64 => 8,
        }
    }

    /// The limits of an integer type; 0 to 1 for booleans and floats.
    pub fn default_range(self) -> (f64, f64) {
        match self {
            Self::Bool | Self::Float32 | Self::Float64 => (0.0, 1.0),
            Self::Uint8 => (0.0, u8::MAX.into()),
            Self::Uint16 => (0.0, u16::MAX.into()),
            Self::Uint32 => (0.0, u32::MAX.into()),
            Self::Uint64 => (0.0, u64::MAX as f64),
            Self::Int8 => (i8::MIN.into(), i8::MAX.into()),
            Self::Int16 => (i16::MIN.into(), i16::MAX.into()),
            Self::Int32 => (i32::MIN.into(), i32::MAX.into()),
            Self::Int64 => (i64::MIN as f64, i64::MAX as f64),
        }
    }

    /// The value in `bytes` (little endian, [`Self::size`] of them) as a number.
    fn number(self, bytes: &[u8]) -> f64 {
        fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
            bytes.try_into().expect("the size of the data type")
        }
        match self {
            Self::Bool | Self::Uint8 => bytes[0].into(),
            Self::Int8 => i8::from_le_bytes(array(bytes)).into(),
            Self::Uint16 => u16::from_le_bytes(array(bytes)).into(),
            Self::Int16 => i16::from_le_bytes(array(bytes)).into(),
            Self::Uint32 => u32::from_le_bytes(array(bytes)).into(),
            Self::Int32 => i32::from_le_bytes(array(bytes)).into(),
            Self::Float32 => f32::from_le_bytes(array(bytes)).into(),
            Self::Uint64 => u64::from_le_bytes(array(bytes)) as f64,
            Self::Int64 => i64::from_le_bytes(array(bytes)) as f64,
            Self::Float64 => f64::from_le_bytes(array(bytes)),
        }
    }

    /// The exact value in `bytes` as text.
    fn text(self, bytes: &[u8]) -> String {
        match self {
            Self::Bool => (if bytes[0] == 0 { "False" } else { "True" }).into(),
            // The shortest text that reads back as the same value.
            Self::Float32 => format!("{:?}", self.number(bytes) as f32),
            Self::Float64 => format!("{:?}", self.number(bytes)),
            // Beyond what a float holds exactly.
            Self::Uint64 => u64::from_le_bytes(bytes.try_into().expect("8 bytes")).to_string(),
            Self::Int64 => i64::from_le_bytes(bytes.try_into().expect("8 bytes")).to_string(),
            _ => (self.number(bytes) as i64).to_string(),
        }
    }
}

/// The values of one image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pixels {
    pub dtype: Dtype,
    pub width: u32,
    pub height: u32,
    /// 1 (gray), 2 (gray and alpha), 3 (RGB) or 4 (RGBA).
    pub channels: u32,
    /// Row by row, the channels of a pixel together, little endian.
    #[serde(with = "as_base64")]
    pub data: Vec<u8>,
    /// The overlays the image itself carries (see `plexure.Image`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<Shape>,
    /// What `str()` of each says, as the user lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
}

impl Pixels {
    /// Checks that there is as much data as the shape says.
    pub fn validate(&self) -> Result<(), String> {
        let expected = [self.width, self.height, self.channels]
            .iter()
            .try_fold(self.dtype.size(), |n, &d| n.checked_mul(d as usize));
        if (1..=4).contains(&self.channels) && expected == Some(self.data.len()) {
            Ok(())
        } else {
            Err("the image data does not match its shape".into())
        }
    }

    /// The names of the channels.
    pub fn channel_names(&self) -> &'static [&'static str] {
        match self.channels {
            2 => &["gray", "A"],
            3 => &["R", "G", "B"],
            4 => &["R", "G", "B", "A"],
            _ => &["value"],
        }
    }

    /// The exact values of a pixel as text, one per channel.
    pub fn values(&self, x: u32, y: u32) -> Option<Vec<String>> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let size = self.dtype.size();
        let pixel = size * self.channels as usize;
        let start = (y as usize * self.width as usize + x as usize) * pixel;
        let bytes = self.data.get(start..start + pixel)?;
        Some(bytes.chunks(size).map(|v| self.dtype.text(v)).collect())
    }

    /// What to display: the RGBA bytes (alpha not premultiplied) of each pixel of
    /// the rectangle at `x`, `y`, row by row, as `pixel` makes them into what is
    /// wanted. `vmin` is mapped to 0 and `vmax` to 255, and NaN is shown as 0. The
    /// rectangle must be within the image, and the data [valid](Self::validate).
    ///
    /// Images are large and a UI does this while drawing, so there is a loop of
    /// its own for every data type.
    pub fn rgba<T>(
        &self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        range: (f64, f64),
        pixel: impl Fn([u8; 4]) -> T,
    ) -> Vec<T> {
        let (vmin, vmax) = range;
        let scale = 255.0 / (vmax - vmin);
        let byte = move |v: f64| {
            if vmax > vmin {
                // `as` saturates, and turns NaN into 0.
                ((v - vmin) * scale).round() as u8
            } else if v > vmin {
                255
            } else {
                0
            }
        };
        let rect = [x, y, width, height].map(|n| n as usize);
        match self.dtype {
            // So few values that they can all be looked up.
            Dtype::Bool | Dtype::Uint8 | Dtype::Int8 => {
                let table: [u8; 256] = std::array::from_fn(|i| byte(self.dtype.number(&[i as u8])));
                self.mapped(rect, |[b]: [u8; 1]| table[usize::from(b)], pixel)
            }
            Dtype::Uint16 => self.mapped(rect, |b| byte(u16::from_le_bytes(b).into()), pixel),
            Dtype::Int16 => self.mapped(rect, |b| byte(i16::from_le_bytes(b).into()), pixel),
            Dtype::Uint32 => self.mapped(rect, |b| byte(u32::from_le_bytes(b).into()), pixel),
            Dtype::Int32 => self.mapped(rect, |b| byte(i32::from_le_bytes(b).into()), pixel),
            Dtype::Float32 => self.mapped(rect, |b| byte(f32::from_le_bytes(b).into()), pixel),
            Dtype::Uint64 => self.mapped(rect, |b| byte(u64::from_le_bytes(b) as f64), pixel),
            Dtype::Int64 => self.mapped(rect, |b| byte(i64::from_le_bytes(b) as f64), pixel),
            Dtype::Float64 => self.mapped(rect, |b| byte(f64::from_le_bytes(b)), pixel),
        }
    }

    /// [`Self::rgba`] for values of `N` bytes, of which `value` makes what is shown.
    fn mapped<const N: usize, T>(
        &self,
        [x, y, width, height]: [usize; 4],
        value: impl Fn([u8; N]) -> u8,
        pixel: impl Fn([u8; 4]) -> T,
    ) -> Vec<T> {
        let channels = self.channels as usize;
        let row = self.width as usize * channels * N;
        let mut out = Vec::with_capacity(width * height);
        let gray = |v: u8, alpha: u8| pixel([v, v, v, alpha]);
        for line in y..y + height {
            let start = line * row + x * channels * N;
            let (values, _) = self.data[start..start + width * channels * N].as_chunks::<N>();
            match channels {
                1 => out.extend(values.iter().map(|&v| gray(value(v), 255))),
                2 => out.extend(
                    (values.as_chunks::<2>().0.iter()).map(|&[v, a]| gray(value(v), value(a))),
                ),
                3 => out.extend(
                    (values.as_chunks::<3>().0.iter())
                        .map(|&[r, g, b]| pixel([value(r), value(g), value(b), 255])),
                ),
                _ => out.extend(
                    (values.as_chunks::<4>().0.iter())
                        .map(|&[r, g, b, a]| pixel([value(r), value(g), value(b), value(a)])),
                ),
            }
        }
        out
    }
}

/// What is shown of an image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ImageContent {
    Raster(Pixels),
    /// A plot drawn by the SVG backend.
    Svg {
        svg: String,
    },
    /// The answer to an [`ImageQuery::overlay`].
    Shapes {
        overlay: Vec<Shape>,
        /// What `str()` of each says, as the user lists them.
        #[serde(default)]
        texts: Vec<String>,
    },
    /// The answer to an [`ImageQuery::file`].
    File {
        #[serde(with = "as_base64")]
        data: Vec<u8>,
    },
}

mod as_base64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(data))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(D::Error::custom)
    }
}

/// Asks for one image of what a run returned.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageQuery {
    pub run: RunId,
    /// Where in the result the image is; empty if it is the result.
    #[serde(default)]
    pub path: Path,
    /// Which image of a batch; 0 if it is not a batch.
    pub index: u64,
    /// For plots: draw it this way, instead of as it was drawn when the node ran
    /// (the agg backend at twice the figure's dpi).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<PlotRender>,
    /// Not for pixels: the run is that of an overlay node, whose result is the
    /// shapes to draw on image `index` of another node.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overlay: bool,
    /// Not for pixels either: the result is a table, asked for as the bytes of
    /// a file of this format (see [`crate::job`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<crate::job::Format>,
}

/// The answer to an [`ImageQuery`]: the image, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageData {
    pub query: ImageQuery,
    pub content: Result<ImageContent, String>,
}

/// How `POST /query` answers an [`ImageQuery`]: images are large, and as text (the values in base64,
/// within JSON) take a browser long to read. So it is binary: the length of a header
/// (4 bytes, little endian), the header, which is the JSON of everything but the
/// values, and then the values as they are.
impl ImageData {
    pub fn into_bytes(mut self) -> Vec<u8> {
        let data = match &mut self.content {
            Ok(ImageContent::Raster(pixels)) => std::mem::take(&mut pixels.data),
            _ => Vec::new(),
        };
        let header = serde_json::to_vec(&self).expect("always serializable");
        let length = u32::try_from(header.len()).expect("a header of less than 4 GiB");
        let mut bytes = Vec::with_capacity(4 + header.len() + data.len());
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&data);
        bytes
    }

    /// Puts [`Self::into_bytes`] together again from its header and the values
    /// after it, which are not copied.
    pub fn from_parts(header: &[u8], data: Vec<u8>) -> Result<Self, String> {
        let mut image: Self = serde_json::from_slice(header).map_err(|e| e.to_string())?;
        match &mut image.content {
            Ok(ImageContent::Raster(pixels)) => pixels.data = data,
            _ if data.is_empty() => {}
            _ => return Err("unexpected data after the image".into()),
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dims() {
        let s = ImageSpec::new("BxHxWx3", Some(0.0), Some(255.0)).unwrap();
        assert_eq!((s.batch, s.height, s.width), (Some(0), 1, 2));
        assert_eq!((s.channel, s.channels), (Some(3), 3));
        let s = ImageSpec::new("HxW", None, None).unwrap();
        assert_eq!((s.batch, s.channel, s.channels), (None, None, 1));
        let s = ImageSpec::new("Bx4xHxW", None, None).unwrap();
        assert_eq!((s.channel, s.channels, s.height), (Some(1), 4, 2));
        for bad in [
            "", "H", "BxHx3", "HxWx2", "HxWxC", "HxWxH", "HxWx3x1", "hxw",
        ] {
            assert!(ImageSpec::new(bad, None, None).is_err(), "{bad}");
        }
        assert!(ImageSpec::new("HxW", Some(1.0), Some(1.0)).is_err());
        assert!(ImageSpec::new("HxW", Some(f64::NAN), None).is_err());
    }

    #[test]
    fn answers_are_sent_with_the_values_as_they_are() {
        let query = ImageQuery {
            file: None,
            run: 3,
            path: Vec::new(),
            index: 1,
            plot: None,
            overlay: false,
        };
        let data = vec![0, 1, 2, 250, 251, 255];
        for content in [
            Ok(ImageContent::Raster(pixels(Dtype::Uint8, 3, data.clone()))),
            Ok(ImageContent::Svg {
                svg: "<svg/>".into(),
            }),
            Err("no such image".into()),
        ] {
            let raster = matches!(content, Ok(ImageContent::Raster(_)));
            let image = ImageData {
                query: query.clone(),
                content,
            };
            let bytes = image.clone().into_bytes();
            let (length, rest) = bytes.split_first_chunk::<4>().unwrap();
            let (header, values) = rest.split_at(u32::from_le_bytes(*length) as usize);
            assert_eq!(values, if raster { &data[..] } else { &[] });
            assert_eq!(ImageData::from_parts(header, values.to_vec()), Ok(image));
            if !raster {
                assert!(ImageData::from_parts(header, vec![0]).is_err());
            }
        }
        assert!(ImageData::from_parts(b"{", Vec::new()).is_err());
    }

    fn pixels(dtype: Dtype, channels: u32, data: Vec<u8>) -> Pixels {
        let width = (data.len() / (dtype.size() * channels as usize)) as u32;
        Pixels {
            shapes: Vec::new(),
            texts: Vec::new(),
            dtype,
            width,
            height: 1,
            channels,
            data,
        }
    }

    #[test]
    fn takes_a_rectangle_with_any_number_of_channels() {
        // 3 × 2 pixels of gray and alpha; `u16`, so without a table.
        let values: Vec<u8> = (0..12u16).flat_map(|v| (v * 257).to_le_bytes()).collect();
        let mut p = pixels(Dtype::Uint16, 2, values);
        (p.width, p.height) = (3, 2);
        p.validate().unwrap();
        let range = Dtype::Uint16.default_range();
        assert_eq!(
            p.rgba(1, 1, 2, 1, range, |p| p),
            [[8, 8, 8, 9], [10, 10, 10, 11]]
        );
        let p = pixels(Dtype::Int8, 4, vec![-128i8 as u8, 0, 127, 127]);
        let range = Dtype::Int8.default_range();
        assert_eq!(p.rgba(0, 0, 1, 1, range, |p| p), [[0, 128, 255, 255]]);
    }

    #[test]
    fn maps_the_range_to_display_bytes() {
        let floats = [-1.0f32, 0.0, 0.5, 2.0, f32::NAN];
        let p = pixels(
            Dtype::Float32,
            1,
            floats.iter().flat_map(|v| v.to_le_bytes()).collect(),
        );
        p.validate().unwrap();
        let red = p.rgba(0, 0, 5, 1, (0.0, 1.0), |[red, ..]| red);
        assert_eq!(red, [0, 0, 128, 255, 0]);

        let p = pixels(Dtype::Uint8, 3, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(p.rgba(1, 0, 1, 1, (0.0, 255.0), |p| p), [[4, 5, 6, 255]]);
        let p = pixels(Dtype::Int16, 1, vec![0, 0x80, 0xff, 0x7f]);
        assert_eq!(
            p.rgba(0, 0, 2, 1, Dtype::Int16.default_range(), |p| p),
            [[0, 0, 0, 255], [255, 255, 255, 255]]
        );
    }

    #[test]
    fn gives_exact_values() {
        let p = pixels(Dtype::Uint64, 1, u64::MAX.to_le_bytes().to_vec());
        assert_eq!(p.values(0, 0).unwrap(), ["18446744073709551615"]);
        let p = pixels(Dtype::Float32, 1, 0.1f32.to_le_bytes().to_vec());
        assert_eq!(p.values(0, 0).unwrap(), ["0.1"]);
        let p = pixels(Dtype::Int8, 3, vec![255, 0, 1]);
        assert_eq!(p.values(0, 0).unwrap(), ["-1", "0", "1"]);
        assert_eq!(p.values(1, 0), None);
    }

    #[test]
    fn data_is_sent_as_base64_and_checked() {
        let p = pixels(Dtype::Uint8, 1, vec![1, 2, 3]);
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""dtype":"uint8""#) && json.contains(r#""AQID""#));
        assert_eq!(serde_json::from_str::<Pixels>(&json).unwrap(), p);
        let mut short = p;
        short.data.pop();
        assert!(short.validate().is_err());
    }

    #[test]
    fn contents_are_told_apart() {
        let raster = ImageContent::Raster(pixels(Dtype::Uint8, 1, vec![7]));
        let svg = ImageContent::Svg {
            svg: "<svg/>".into(),
        };
        for content in [raster, svg] {
            let json = serde_json::to_string(&content).unwrap();
            assert_eq!(
                serde_json::from_str::<ImageContent>(&json).unwrap(),
                content
            );
        }
    }

    #[test]
    fn finds_the_array_index() {
        let info = |dims: &str| ImageInfo {
            source: None,
            dims: Some(dims.into()),
            batch: None,
            width: 8,
            height: 8,
            channels: 3,
            dtype: "uint8".into(),
            note: None,
            vmin: None,
            vmax: None,
            figure: false,
        };
        assert_eq!(
            info("BxHxWx3").array_index(2, 3, 5).unwrap(),
            "[2, 5, 3, :]"
        );
        assert_eq!(info("1xWxH").array_index(0, 3, 5).unwrap(), "[0, 3, 5]");
    }

    #[test]
    fn plot_settings_are_checked() {
        let fixed = PlotSettings::new(None, None, Some((800, 600)), None).unwrap();
        assert_eq!(
            (fixed.resolution, fixed.width, fixed.height),
            (PlotResolution::Fixed, 800, 600)
        );
        let area = PlotSettings::new(Some("agg"), Some("area"), None, Some(false)).unwrap();
        assert_eq!(area.resolution, PlotResolution::PlotArea);
        let svg = PlotSettings::new(Some("svg"), None, None, None).unwrap();
        assert_eq!(svg.backend, PlotBackend::Svg);
        // What describes a picture makes one; else a plot is interactive.
        assert!(!fixed.interactive && !area.interactive && !svg.interactive);
        assert!(
            PlotSettings::new(None, None, None, None)
                .unwrap()
                .interactive
        );
        assert!(
            !PlotSettings::new(None, None, None, Some(false))
                .unwrap()
                .interactive
        );
        for (backend, resolution, size) in [
            (Some("pdf"), None, None),
            (Some("svg"), Some("area"), None),
            (None, Some("huge"), None),
            (None, None, Some((10, 600))),
            (None, None, Some((800, 100_000))),
        ] {
            assert!(PlotSettings::new(backend, resolution, size, None).is_err());
        }
        for (backend, resolution) in [(Some("agg"), None), (None, Some("area"))] {
            assert!(PlotSettings::new(backend, resolution, None, Some(true)).is_err());
        }
    }
}
