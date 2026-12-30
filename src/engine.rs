use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use libjpeg_turbo_rs::{Encoder as TurboJpegEncoder, PixelFormat, Subsampling, decompress_to};
use takumi::prelude::{
    Bitmap, FontResource, Fonts, FromHtmlOptions, ImageSource, MeasuredNode, Node, OutputFormat,
    Quality, RenderOptions, StyleSheet, Viewport,
};
use takumi::unstable::base::resources::image_buffer::ImageBuffer;
use takumi::{needs, parse_html, uncovered_characters};

use crate::model::Issue;

/// A parsed template plus the fonts, stylesheet, and viewport it renders with.
pub struct Prepared {
    pub node: Node,
    pub stylesheet: Arc<StyleSheet>,
    pub css: Vec<String>,
    pub fonts: Fonts,
    pub viewport: (u32, u32),
    pub root: PathBuf,
}

/// Load every font file in `dir` into a fresh Takumi font registry.
pub fn load_fonts(dir: Option<&Path>) -> Result<Fonts, String> {
    let mut fonts = Fonts::default();
    let Some(dir) = dir else {
        return Ok(fonts);
    };

    let entries = fs::read_dir(dir)
        .map_err(|e| format!("cannot read font directory {}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2"
                    )
                })
                .unwrap_or(false)
        })
        .collect();
    paths.sort();

    if paths.is_empty() {
        return Err(format!("no font files found in {}", dir.display()));
    }

    for path in paths {
        let bytes =
            fs::read(&path).map_err(|e| format!("cannot read font {}: {e}", path.display()))?;
        fonts
            .register(FontResource::new(bytes))
            .map_err(|e| format!("cannot register font {}: {e}", path.display()))?;
    }

    Ok(fonts)
}

/// Parse the (slot-substituted) HTML and collect its `<style>` CSS.
pub fn prepare(
    html: &str,
    fonts: Fonts,
    viewport: (u32, u32),
    root: PathBuf,
) -> Result<Prepared, String> {
    let parsed = parse_html(html, FromHtmlOptions::default())
        .map_err(|e| format!("HTML parse error: {e}"))?;
    let css = parsed.css;
    let stylesheet = Arc::new(StyleSheet::parse_list_loosy(css.clone()));

    Ok(Prepared {
        node: parsed.node,
        stylesheet,
        css,
        fonts,
        viewport,
        root,
    })
}

impl Prepared {
    /// Replace the document, keeping the loaded fonts.
    pub fn set_html(&mut self, html: &str) -> Result<(), String> {
        let parsed = parse_html(html, FromHtmlOptions::default())
            .map_err(|e| format!("HTML parse error: {e}"))?;
        self.stylesheet = Arc::new(StyleSheet::parse_list_loosy(parsed.css.clone()));
        self.css = parsed.css;
        self.node = parsed.node;
        Ok(())
    }
}

fn build_options<'a>(
    prepared: &'a Prepared,
    images: &HashMap<Arc<str>, ImageSource>,
) -> RenderOptions<'a> {
    RenderOptions::builder()
        .viewport(Viewport::new(prepared.viewport))
        .node(prepared.node.clone())
        .fonts(&prepared.fonts)
        .stylesheet(prepared.stylesheet.clone())
        .images(images.clone())
        .build()
}

/// Images resolved from the template's `src`/`url(...)` references.
pub struct ResolvedImages {
    pub images: HashMap<Arc<str>, ImageSource>,
    pub issues: Vec<Issue>,
}

/// Decoded local images shared by the jobs of one batch, keyed by file path.
pub type ImageCache = Mutex<HashMap<PathBuf, ImageSource>>;

fn load_image(path: &Path) -> Result<ImageSource, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read asset: {e}"))?;
    // JPEG always goes through libjpeg-turbo: Takumi's zune-jpeg cannot decode some
    // print-resolution files, and accepts truncated streams as gray-filled successes.
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return decode_jpeg_turbo(&bytes)
            .ok_or_else(|| "cannot decode asset: invalid or truncated JPEG".to_string());
    }
    ImageSource::from_bytes(&bytes).map_err(|e| format!("cannot decode asset: {e}"))
}

fn decode_jpeg_turbo(bytes: &[u8]) -> Option<ImageSource> {
    let image = decompress_to(bytes, PixelFormat::Rgba).ok()?;
    let width = u32::try_from(image.width).ok()?;
    let height = u32::try_from(image.height).ok()?;
    ImageBuffer::from_rgba_bytes(image.data, width, height).map(ImageSource::from)
}

// Two jobs may load the same file at once on a cold cache; the duplicate is
// harmless and keeps the lock out of file IO.
fn load_cached(path: &Path, cache: Option<&ImageCache>) -> Result<ImageSource, String> {
    let Some(cache) = cache else {
        return load_image(path);
    };
    let hit = cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .cloned();
    if let Some(source) = hit {
        return Ok(source);
    }
    let source = load_image(path)?;
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf(), source.clone());
    Ok(source)
}

/// Find every image the template references and load local files relative to `root`.
pub fn resolve_images(prepared: &Prepared, cache: Option<&ImageCache>) -> ResolvedImages {
    let empty = HashMap::new();
    let required = needs(build_options(prepared, &empty));
    let mut images: HashMap<Arc<str>, ImageSource> = HashMap::new();
    let mut issues = Vec::new();

    for url in required.images {
        if url.starts_with("data:") {
            continue;
        }
        if url.contains("://") || url.starts_with("//") {
            issues.push(
                Issue::new(
                    "asset_missing",
                    "remote assets are not supported; use a local file",
                )
                .path(url),
            );
            continue;
        }

        let as_path = Path::new(&url);
        let path = if as_path.is_absolute() {
            as_path.to_path_buf()
        } else {
            prepared.root.join(as_path)
        };

        match load_cached(&path, cache) {
            Ok(source) => {
                images.insert(Arc::from(url.as_str()), source);
            }
            Err(message) => {
                issues.push(Issue::new("asset_missing", message).path(path.display().to_string()));
            }
        }
    }

    ResolvedImages { images, issues }
}

/// Takumi's per-render canvas budget; larger viewports are drawn in strips.
const MAX_PIXELS: u64 = 64_000_000;

pub fn render_bitmap(
    prepared: &Prepared,
    images: &HashMap<Arc<str>, ImageSource>,
) -> Result<Bitmap, String> {
    let (width, height) = prepared.viewport;
    if u64::from(width) * u64::from(height) <= MAX_PIXELS {
        return takumi::render(build_options(prepared, images))
            .map_err(|e| format!("render failed: {e}"));
    }
    render_strips(prepared, images, (MAX_PIXELS / u64::from(width)) as u32)
}

/// Render `step`-pixel-high windows of the page and stack them. The page is
/// shifted by moving `<body>`, so an oversized template needs a `<body>` element.
fn render_strips(
    prepared: &Prepared,
    images: &HashMap<Arc<str>, ImageSource>,
    step: u32,
) -> Result<Bitmap, String> {
    let (width, height) = prepared.viewport;
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    for top in (0..height).step_by(step as usize) {
        let mut css = prepared.css.clone();
        css.push(format!("body{{position:relative;top:-{top}px}}"));
        let options = RenderOptions::builder()
            .viewport(Viewport::new((width, step.min(height - top))))
            .node(prepared.node.clone())
            .fonts(&prepared.fonts)
            .stylesheet(Arc::new(StyleSheet::parse_list_loosy(css)))
            .images(images.clone())
            .build();
        let strip = takumi::render(options).map_err(|e| format!("render failed: {e}"))?;
        data.extend_from_slice(strip.as_raw());
    }
    Bitmap::from_raw(width, height, data).ok_or_else(|| "render failed: strip size".to_string())
}

pub fn measure_tree(
    prepared: &Prepared,
    images: &HashMap<Arc<str>, ImageSource>,
) -> Result<MeasuredNode, String> {
    takumi::measure(build_options(prepared, images)).map_err(|e| format!("measure failed: {e}"))
}

pub fn uncovered_glyphs(
    prepared: &Prepared,
    images: &HashMap<Arc<str>, ImageSource>,
) -> Result<Vec<char>, String> {
    uncovered_characters(build_options(prepared, images))
        .map_err(|e| format!("uncovered-character check failed: {e}"))
}

/// Pick an encoder from an explicit `--format`, the output extension, or PNG.
pub fn output_format(
    explicit: Option<&str>,
    out: &Path,
    quality: u8,
) -> Result<OutputFormat, String> {
    let name = explicit
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| {
            out.extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
        })
        .unwrap_or_else(|| "png".to_string());

    match name.as_str() {
        "png" => Ok(OutputFormat::Png),
        "jpg" | "jpeg" => Ok(OutputFormat::Jpeg {
            quality: Quality::new(quality),
        }),
        "webp" => Ok(OutputFormat::WebP {
            quality: Quality::new(quality),
        }),
        other => Err(format!(
            "unsupported output format: {other} (png, jpeg, webp)"
        )),
    }
}

pub fn write_bitmap(
    bitmap: &Bitmap,
    out: &Path,
    format: OutputFormat,
    max_bytes: Option<u64>,
) -> Result<(), String> {
    let bytes = encode_bitmap(bitmap, format, max_bytes)?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create directory {}: {e}", parent.display()))?;
    }
    fs::write(out, bytes).map_err(|e| format!("cannot write {}: {e}", out.display()))
}

/// Fast JPEG encode through libjpeg-turbo-rs.
///
/// 4:2:0 chroma subsampling and non-optimized Huffman tables match Pillow's
/// default JPEG output for quality < 95 and encode in roughly a third of the
/// time of the previous pure-Rust encoder.
fn encode_jpeg_fast(bitmap: &Bitmap, quality: u8) -> Result<Vec<u8>, String> {
    TurboJpegEncoder::new(
        bitmap.as_raw(),
        bitmap.width() as usize,
        bitmap.height() as usize,
        PixelFormat::Rgba,
    )
    .quality(quality)
    .subsampling(Subsampling::S420)
    .optimize_huffman(false)
    .encode()
    .map_err(|e| format!("encode failed: {e}"))
}

fn encode_bitmap(
    bitmap: &Bitmap,
    format: OutputFormat,
    max_bytes: Option<u64>,
) -> Result<Vec<u8>, String> {
    if let Some(limit) = max_bytes {
        let OutputFormat::Jpeg { quality } = format else {
            return Err("--max-bytes is only supported for jpeg output".to_string());
        };

        let mut quality = quality.get().clamp(1, 100);
        loop {
            let bytes = encode_jpeg_fast(bitmap, quality)?;

            if bytes.len() as u64 <= limit || quality <= 35 {
                return Ok(bytes);
            }

            let over_ratio = if limit == 0 {
                f64::INFINITY
            } else {
                bytes.len() as f64 / limit as f64
            };
            quality = next_quality(quality, over_ratio);
        }
    }

    if let OutputFormat::Jpeg { quality } = format {
        return encode_jpeg_fast(bitmap, quality.get());
    }

    let mut bytes = Vec::new();
    takumi::write_image(bitmap, &mut bytes, format).map_err(|e| format!("encode failed: {e}"))?;
    Ok(bytes)
}

/// Pick the next lower JPEG quality after an encode overshot `max_bytes`.
///
/// Empirically each 5 quality points shrink this encoder's output by about 9%,
/// so one oversized encode is enough to estimate a jump. The step is clamped
/// to 5..=20 and never drops below the quality floor of 35.
fn next_quality(current: u8, over_ratio: f64) -> u8 {
    if current <= 35 {
        return current;
    }
    if !over_ratio.is_finite() || over_ratio > 1e6 {
        return current.saturating_sub(20).max(35);
    }
    let steps = (over_ratio.ln() / 1.09_f64.ln()).max(0.0);
    let step = (steps * 5.0).clamp(5.0, 20.0).floor() as u8;
    current.saturating_sub(step).max(35)
}

#[cfg(test)]
mod tests {
    use super::{ImageCache, load_cached, next_quality};

    #[test]
    fn strips_match_a_single_render() {
        let html = r#"<!DOCTYPE html><html><head><style>body{margin:0}
            .a{width:200px;height:200px;background:linear-gradient(#f00,#00f)}
            .b{position:absolute;left:20px;top:40px;width:80px;height:25px;background:#0f0;filter:drop-shadow(8px 8px 6px #000)}
            </style></head><body><div class="a"></div><div class="b"></div></body></html>"#;
        let prepared =
            super::prepare(html, Default::default(), (200, 200), std::env::temp_dir()).unwrap();
        let images = Default::default();
        let whole = super::render_bitmap(&prepared, &images).unwrap();
        let strips = super::render_strips(&prepared, &images, 70).unwrap();
        let differing = whole
            .as_raw()
            .iter()
            .zip(strips.as_raw())
            .filter(|(a, b)| a.abs_diff(**b) > 2)
            .count();
        assert_eq!(differing, 0);
    }

    #[test]
    fn cached_image_is_not_read_again() {
        // 1x1 transparent GIF
        let gif: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\0\0\0!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        let path = std::env::temp_dir().join(format!("sashigane-cache-{}.gif", std::process::id()));
        std::fs::write(&path, gif).unwrap();
        let cache = ImageCache::default();

        load_cached(&path, Some(&cache)).unwrap();
        std::fs::remove_file(&path).unwrap();

        assert!(load_cached(&path, Some(&cache)).is_ok());
        assert!(load_cached(&path, None).is_err());
    }

    #[test]
    fn turbo_decoder_rejects_truncated_jpeg() {
        let pixels = [200u8; 8 * 8 * 4];
        let jpeg = super::TurboJpegEncoder::new(&pixels, 8, 8, super::PixelFormat::Rgba)
            .encode()
            .unwrap();
        let path = std::env::temp_dir().join(format!("sashigane-jpeg-{}.jpg", std::process::id()));
        std::fs::write(&path, &jpeg).unwrap();
        assert!(super::load_image(&path).is_ok());

        std::fs::write(&path, &jpeg[..jpeg.len() * 6 / 10]).unwrap();
        assert!(super::load_image(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn quality_jump_is_estimated_from_oversize_ratio() {
        // 841KB vs 650KB limit -> jump from 95 straight to 81
        assert_eq!(next_quality(95, 841.0 / 650.0), 81);

        // 711KB vs 650KB -> small step (clamped to 5)
        assert_eq!(next_quality(90, 711.0 / 650.0), 85);

        // Already at the floor
        assert_eq!(next_quality(35, 2.0), 35);
    }

    #[test]
    fn quality_jump_is_bounded() {
        assert_eq!(next_quality(95, f64::INFINITY), 75);
        assert_eq!(next_quality(95, 1.0001), 90);
        assert!(next_quality(40, 1.5) >= 35);
    }
}
