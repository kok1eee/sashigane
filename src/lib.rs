pub mod batch;
pub mod check;
pub mod derive;
pub mod diff;
pub mod engine;
pub mod fit;
pub mod layout;
pub mod model;
pub mod template;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use takumi::prelude::Fonts;

use crate::engine::{ImageCache, Prepared, ResolvedImages};
use crate::template::{Substitution, apply_slots, set_font_sizes};

pub struct Session {
    pub substitution: Substitution,
    pub prepared: Prepared,
    pub resolved: ResolvedImages,
    pub fit: Vec<fit::Fit>,
}

pub fn open_session(
    template: &Path,
    data_source: &str,
    viewport: &str,
    fonts_dir: Option<&Path>,
    root: Option<&Path>,
) -> Result<Session, String> {
    let html = fs::read_to_string(template)
        .map_err(|e| format!("cannot read template {}: {e}", template.display()))?;
    let viewport = parse_viewport(viewport)?;
    let root = root
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_root(template));
    open_session_from_html(html, data_source, viewport, fonts_dir, root)
}

pub fn open_session_from_html(
    html: String,
    data_source: &str,
    viewport: (u32, u32),
    fonts_dir: Option<&Path>,
    root: PathBuf,
) -> Result<Session, String> {
    let data = load_data(data_source)?;
    let fonts = engine::load_fonts(fonts_dir)?;
    build_session(&html, &data, viewport, fonts, root, None)
}

pub fn build_session(
    html: &str,
    data: &BTreeMap<String, String>,
    viewport: (u32, u32),
    fonts: Fonts,
    root: PathBuf,
    images: Option<&ImageCache>,
) -> Result<Session, String> {
    let data = derive::derive(html, data)?;
    let html = derive::date_art(html, &data, &root);
    let mut substitution = apply_slots(&html, &data);
    let mut prepared = engine::prepare(&substitution.html, fonts, viewport, root)?;
    let resolved = engine::resolve_images(&prepared, images);
    let fit = fit::solve(&html, &mut substitution, &mut prepared, &resolved)?;
    if !fit.is_empty() {
        // fit may have broken a value into two lines.
        let mut data = data;
        for (key, value) in &mut data {
            if let Some(fitted) = substitution.slot_values.get(key) {
                value.clone_from(fitted);
            }
        }
        let sizes = fit.iter().map(|f| (f.slot.clone(), f.size)).collect();
        substitution.html = apply_slots(&set_font_sizes(&html, &sizes), &data).html;
        prepared.set_html(&substitution.html)?;
    }

    Ok(Session {
        substitution,
        prepared,
        resolved,
        fit,
    })
}

pub fn default_root(template: &Path) -> PathBuf {
    template
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

pub fn load_data(source: &str) -> Result<BTreeMap<String, String>, String> {
    let raw = if source == "-" {
        let mut buffer = String::new();
        std::io::stdin()
            .read_to_string(&mut buffer)
            .map_err(|e| format!("cannot read data from stdin: {e}"))?;
        buffer
    } else {
        fs::read_to_string(source).map_err(|e| format!("cannot read data file {source}: {e}"))?
    };

    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("data is not valid JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "data must be a JSON object".to_string())?;

    let mut result = BTreeMap::new();
    for (key, value) in object {
        let text = match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Number(number) => number.to_string(),
            serde_json::Value::Bool(flag) => flag.to_string(),
            serde_json::Value::Null => {
                return Err(format!(
                    "data value for '{key}' is null; use a string, number, or boolean"
                ));
            }
            _ => {
                return Err(format!(
                    "data value for '{key}' must be a string, number, or boolean"
                ));
            }
        };
        result.insert(key.clone(), text);
    }

    Ok(result)
}

pub fn parse_viewport(input: &str) -> Result<(u32, u32), String> {
    let (width_text, height_text) = input
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("invalid viewport '{input}': expected WxH, e.g. 1200x630"))?;

    let width: u32 = width_text
        .trim()
        .parse()
        .map_err(|_| format!("invalid viewport width in '{input}'"))?;
    let height: u32 = height_text
        .trim()
        .parse()
        .map_err(|_| format!("invalid viewport height in '{input}'"))?;

    check_viewport(width, height)?;

    Ok((width, height))
}

pub fn check_viewport(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!(
            "viewport '{width}x{height}' must have non-zero width and height"
        ));
    }
    if u64::from(width) * u64::from(height) > 200_000_000 {
        return Err(format!(
            "viewport '{width}x{height}' exceeds the 200 megapixel limit"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_viewport() {
        assert_eq!(parse_viewport("1200x630").unwrap(), (1200, 630));
        assert!(parse_viewport("1200").is_err());
        assert!(parse_viewport("0x630").is_err());
        assert!(parse_viewport("20000x20000").is_err());
    }
}
