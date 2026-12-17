//! Writes the files of the exports of jobs (see `plexure_core::job`): the
//! encoding of what the worker sends, and where and how it is put on the disk.
//! Asking the worker, and telling the job what came of it, is the session's.

use plexure_core::job::Format;
use plexure_core::{ImageContent, ImageInfo, Pixels, Written};
use std::path::{Component, Path, PathBuf};

/// The bytes of the file of `format` which show `content` as the image shows
/// it: `vmin` and `vmax` of `info` applied, 8 bits per channel.
pub fn encode(
    format: Format,
    content: &ImageContent,
    info: &ImageInfo,
) -> Result<Vec<u8>, String> {
    match (format, content) {
        (Format::Svg, ImageContent::Svg { svg }) => Ok(svg.clone().into_bytes()),
        (Format::Svg, _) => Err("the plot was not drawn as SVG".into()),
        (_, ImageContent::Svg { .. }) => Err("the plot was drawn as SVG".into()),
        (_, ImageContent::Shapes { .. } | ImageContent::File { .. }) => {
            Err("this is no image".into())
        }
        (Format::Png, ImageContent::Raster(pixels)) => png(pixels, info),
        (Format::Tiff, ImageContent::Raster(pixels)) => tiff(pixels, info),
        _ => Err("a table is no image".into()),
    }
}

/// The channels of every pixel, as many as the file has.
fn samples(pixels: &Pixels, info: &ImageInfo, keep: u32) -> Result<Vec<u8>, String> {
    pixels.validate()?;
    let range = info.range(pixels.dtype);
    let rgba = pixels.rgba(0, 0, pixels.width, pixels.height, range, |p| p);
    let mut out = Vec::with_capacity(rgba.len() * keep as usize);
    for [r, g, b, a] in rgba {
        match keep {
            1 => out.push(r),
            2 => out.extend([r, a]),
            3 => out.extend([r, g, b]),
            _ => out.extend([r, g, b, a]),
        }
    }
    Ok(out)
}

fn png(pixels: &Pixels, info: &ImageInfo) -> Result<Vec<u8>, String> {
    let (color, keep) = match pixels.channels {
        1 => (png::ColorType::Grayscale, 1),
        2 => (png::ColorType::GrayscaleAlpha, 2),
        3 => (png::ColorType::Rgb, 3),
        _ => (png::ColorType::Rgba, 4),
    };
    let data = samples(pixels, info, keep)?;
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, pixels.width, pixels.height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&data))
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn tiff(pixels: &Pixels, info: &ImageInfo) -> Result<Vec<u8>, String> {
    use tiff::encoder::colortype::{Gray8, RGB8, RGBA8};
    let (w, h) = (pixels.width, pixels.height);
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut encoder = tiff::encoder::TiffEncoder::new(&mut bytes).map_err(|e| e.to_string())?;
    let written = match pixels.channels {
        1 => encoder.write_image::<Gray8>(w, h, &samples(pixels, info, 1)?),
        3 => encoder.write_image::<RGB8>(w, h, &samples(pixels, info, 3)?),
        // Gray and alpha have no color type of their own: gray is red, green and blue.
        _ => {
            pixels.validate()?;
            let rgba = pixels.rgba(0, 0, w, h, info.range(pixels.dtype), |p| p);
            encoder.write_image::<RGBA8>(w, h, rgba.as_flattened())
        }
    };
    written.map_err(|e| e.to_string())?;
    Ok(bytes.into_inner())
}

/// `path` with `.` and `..` worked out, without looking at the disk.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Where `path` really is, whatever of it does not exist yet: symbolic links
/// of what exists are followed.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return rest.iter().rev().fold(real, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

/// The base directory of a job (see `Job::base`): `base` relative to `root`
/// (or absolute), the root itself if there is none.
pub fn base_dir(root: &Path, base: Option<&str>) -> PathBuf {
    match base.map(str::trim).filter(|b| !b.is_empty()) {
        Some(base) => normalized(&root.join(base)),
        None => root.to_owned(),
    }
}

/// Where the file of `template` goes: relative to `base`, which patterns do
/// not leave (the session refuses `..`), nor with `confine` may it leave that
/// directory, whatever `..` or links say.
pub fn place(base: &Path, relative: &str, confine: Option<&Path>) -> Result<PathBuf, String> {
    let full = normalized(&std::path::absolute(base).map_err(|e| e.to_string())?.join(relative));
    if let Some(root) = confine {
        let root = resolved(&std::path::absolute(root).map_err(|e| e.to_string())?);
        if !resolved(&full).starts_with(&root) {
            return Err(format!(
                "`{relative}` is outside {}, where this server lets files be written",
                root.display()
            ));
        }
    }
    Ok(full)
}

/// Puts `bytes` in the file at `path`, making its directory, unless it is as
/// it would be (then it is not touched). A file which exists with other bytes
/// is not replaced unless `overwrite` says so (the user confirmed it): it is
/// counted as pending and left alone. A file is made whole or not at all.
pub fn write(
    path: &Path,
    bytes: &[u8],
    confine: Option<&Path>,
    overwrite: bool,
) -> Result<Written, String> {
    let failed = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    // Links count too: checked before anything is made.
    if let Some(root) = confine {
        let root = resolved(&std::path::absolute(root).map_err(|e| e.to_string())?);
        if !resolved(path).starts_with(&root) {
            return Err(format!("{} is outside {}", path.display(), root.display()));
        }
    }
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(Written {
            unchanged: 1,
            ..Written::default()
        });
    }
    if !overwrite && path.exists() {
        return Ok(Written {
            pending: 1,
            ..Written::default()
        });
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| failed(&e))?;
    }
    let name = path.file_name().ok_or_else(|| failed(&"no file name"))?;
    let mut temporary = name.to_owned();
    temporary.push(".plexure-tmp");
    let temporary = path.with_file_name(temporary);
    std::fs::write(&temporary, bytes).map_err(|e| failed(&e))?;
    std::fs::rename(&temporary, path).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        failed(&e)
    })?;
    Ok(Written {
        written: 1,
        ..Written::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use plexure_core::Dtype;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plexure-export-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn info(vmin: Option<f64>, vmax: Option<f64>, channels: u32) -> ImageInfo {
        ImageInfo {
            dims: None,
            batch: None,
            width: 3,
            height: 2,
            channels,
            dtype: "uint16".into(),
            note: None,
            vmin,
            vmax,
            figure: false,
            source: None,
        }
    }

    /// 3 by 2 pixels of `uint16` with `channels`.
    fn pixels(channels: u32) -> Pixels {
        let count = 6 * channels;
        let values: Vec<u16> = (0..count).map(|i| (i * 1000) as u16).collect();
        Pixels {
            dtype: Dtype::Uint16,
            width: 3,
            height: 2,
            channels,
            data: values.iter().flat_map(|v| v.to_le_bytes()).collect(),
            shapes: Vec::new(),
            texts: Vec::new(),
        }
    }

    /// What the image view shows: RGBA of every pixel.
    fn shown(pixels: &Pixels, info: &ImageInfo) -> Vec<[u8; 4]> {
        let range = info.range(pixels.dtype);
        pixels.rgba(0, 0, pixels.width, pixels.height, range, |p| p)
    }

    fn rgba_of_png(bytes: &[u8]) -> Vec<[u8; 4]> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut buffer).unwrap();
        let data = &buffer[..frame.buffer_size()];
        let n = frame.color_type.samples();
        data.chunks(n)
            .map(|p| match n {
                1 => [p[0], p[0], p[0], 255],
                2 => [p[0], p[0], p[0], p[1]],
                3 => [p[0], p[1], p[2], 255],
                _ => [p[0], p[1], p[2], p[3]],
            })
            .collect()
    }

    fn rgba_of_tiff(bytes: &[u8]) -> Vec<[u8; 4]> {
        use tiff::decoder::{Decoder, DecodingResult};
        let mut decoder = Decoder::new(std::io::Cursor::new(bytes)).unwrap();
        let color = decoder.colortype().unwrap();
        let DecodingResult::U8(data) = decoder.read_image().unwrap() else {
            panic!("8 bits per channel");
        };
        let n = match color {
            tiff::ColorType::Gray(8) => 1,
            tiff::ColorType::RGB(8) => 3,
            tiff::ColorType::RGBA(8) => 4,
            other => panic!("{other:?}"),
        };
        data.chunks(n)
            .map(|p| match n {
                1 => [p[0], p[0], p[0], 255],
                3 => [p[0], p[1], p[2], 255],
                _ => [p[0], p[1], p[2], p[3]],
            })
            .collect()
    }

    #[test]
    fn png_and_tiff_of_16_bit_images_are_what_the_view_shows() {
        for channels in [1, 2, 3, 4] {
            let pixels = pixels(channels);
            // A range which makes the values different from their 8 bit shape.
            let info = info(Some(1000.0), Some(9000.0), channels);
            let content = ImageContent::Raster(pixels.clone());
            let expected = shown(&pixels, &info);
            let bytes = encode(Format::Png, &content, &info).unwrap();
            assert_eq!(rgba_of_png(&bytes), expected, "png of {channels} channels");
            let bytes = encode(Format::Tiff, &content, &info).unwrap();
            assert_eq!(rgba_of_tiff(&bytes), expected, "tiff of {channels} channels");
        }
    }

    #[test]
    fn svg_is_written_as_it_is_and_only_for_svg() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>".to_owned();
        let content = ImageContent::Svg { svg: svg.clone() };
        let info = info(None, None, 1);
        let bytes = encode(Format::Svg, &content, &info).unwrap();
        assert_eq!(bytes, svg.as_bytes());
        assert!(encode(Format::Png, &content, &info).is_err());
        let raster = ImageContent::Raster(pixels(1));
        assert!(encode(Format::Svg, &raster, &info).is_err());
    }

    #[test]
    fn a_file_which_is_as_it_would_be_is_not_touched() {
        let dir = scratch("untouched");
        let path = dir.join("a/b.png");
        let first = write(&path, b"one", None, false).unwrap();
        assert_eq!((first.written, first.unchanged), (1, 0));
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let again = write(&path, b"one", None, false).unwrap();
        assert_eq!((again.written, again.unchanged), (0, 1));
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
        // Other bytes are not written until the user says so.
        let held = write(&path, b"two", None, false).unwrap();
        assert_eq!((held.written, held.unchanged, held.pending), (0, 0, 1));
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        assert_eq!(write(&path, b"two", None, true).unwrap().written, 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        // No half-written files are left.
        let names: Vec<_> = std::fs::read_dir(dir.join("a")).unwrap().collect();
        assert_eq!(names.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_base_is_the_root_unless_one_is_chosen() {
        let root = Path::new("/srv/project");
        assert_eq!(base_dir(root, None), root);
        assert_eq!(base_dir(root, Some("")), root);
        assert_eq!(base_dir(root, Some("out/a")), Path::new("/srv/project/out/a"));
        assert_eq!(base_dir(root, Some("/elsewhere")), Path::new("/elsewhere"));
        assert_eq!(base_dir(root, Some("../up")), Path::new("/srv/up"));
    }

    #[test]
    fn directories_made_by_placeholders_are_made() {
        let dir = scratch("directories");
        let path = place(&dir, "m_a/f1/spectrum.png", None).unwrap();
        assert_eq!(write(&path, b"x", None, false).unwrap().written, 1);
        assert!(dir.join("m_a/f1/spectrum.png").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn confined_files_stay_below_the_root() {
        let root = scratch("confined");
        let script = root.join("project");
        std::fs::create_dir_all(&script).unwrap();
        let inside = place(&script, "out/{x}.png", Some(&root)).unwrap();
        assert!(inside.starts_with(&root));
        place(&script, "../other/x.png", Some(&root)).unwrap();
        for outside in ["../../x.png", "/etc/x.png", "out/../../../x.png"] {
            let why = place(&script, outside, Some(&root)).unwrap_err();
            assert!(why.contains("outside"), "{outside}: {why}");
        }
        // Not confined, it may go anywhere.
        place(&script, "../../x.png", None).unwrap();
        // A link out of the root is no way out.
        let elsewhere = scratch("elsewhere");
        std::os::unix::fs::symlink(&elsewhere, root.join("link")).unwrap();
        let why = place(&root, "link/new/x.png", Some(&root)).unwrap_err();
        assert!(why.contains("outside"), "{why}");
        let path = elsewhere.join("x.png");
        assert!(write(&path, b"x", Some(&root), false).is_err());
        assert!(write(&path, b"x", Some(&root), true).is_err());
        assert!(!path.exists());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(elsewhere).unwrap();
    }
}
