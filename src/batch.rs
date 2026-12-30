use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use takumi::prelude::Fonts;

use crate::engine;
use crate::layout::{self, LayoutSpec};
use crate::template::apply_slots;

#[derive(Debug, Deserialize)]
pub struct BatchManifest {
    /// Directory of font files shared by every job.
    #[serde(default)]
    fonts: Option<PathBuf>,
    /// Default asset root for jobs that do not set their own.
    #[serde(default)]
    root: Option<PathBuf>,
    /// Default output format (`png`, `jpeg`, `webp`); by default inferred per job from its `out` extension.
    #[serde(default)]
    format: Option<String>,
    /// Default encoder quality (0-100).
    #[serde(default)]
    quality: Option<u8>,
    /// Default JPEG size limit in bytes.
    #[serde(default)]
    max_bytes: Option<u64>,
    jobs: Vec<BatchJob>,
}

#[derive(Debug, Deserialize)]
struct BatchJob {
    /// Either a layout spec or an HTML template with its viewport.
    #[serde(default)]
    spec: Option<LayoutSpec>,
    #[serde(default)]
    template: Option<PathBuf>,
    #[serde(default)]
    viewport: Option<[u32; 2]>,
    #[serde(default)]
    data: BTreeMap<String, serde_json::Value>,
    out: PathBuf,
    #[serde(default)]
    root: Option<PathBuf>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    quality: Option<u8>,
    #[serde(default)]
    max_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct JobResult {
    pub index: usize,
    pub out: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BatchReport {
    pub ok: bool,
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub elapsed_ms: u128,
    pub results: Vec<JobResult>,
}

fn resolve_path(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn slot_data(
    values: &BTreeMap<String, serde_json::Value>,
) -> Result<BTreeMap<String, String>, String> {
    let mut data = BTreeMap::new();
    for (key, value) in values {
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
        data.insert(key.clone(), text);
    }
    Ok(data)
}

fn run_job(
    job: &BatchJob,
    manifest: &BatchManifest,
    base: &Path,
    default_root: Option<&Path>,
    fonts: &Fonts,
    images: &engine::ImageCache,
) -> Result<u64, String> {
    let data = slot_data(&job.data)?;
    let root = match (&job.root, default_root) {
        (Some(root), _) => resolve_path(base, root),
        (None, Some(root)) => root.to_path_buf(),
        (None, None) => base.to_path_buf(),
    };
    let (prepared, resolved) = match (&job.spec, &job.template, job.viewport) {
        (Some(spec), None, None) => {
            let substitution = apply_slots(&layout::build_html(spec)?, &data);
            let viewport = (spec.viewport[0], spec.viewport[1]);
            let prepared = engine::prepare(&substitution.html, fonts.clone(), viewport, root)?;
            let resolved = engine::resolve_images(&prepared, Some(images));
            (prepared, resolved)
        }
        (None, Some(template), Some([width, height])) => {
            let path = resolve_path(base, template);
            let html = fs::read_to_string(&path)
                .map_err(|e| format!("cannot read template {}: {e}", path.display()))?;
            crate::check_viewport(width, height)?;
            let session = crate::build_session(
                &html,
                &data,
                (width, height),
                fonts.clone(),
                root,
                Some(images),
            )?;
            (session.prepared, session.resolved)
        }
        _ => return Err("a job needs either `spec`, or `template` with `viewport`".to_string()),
    };
    if let Some(issue) = resolved.issues.first() {
        return Err(format!("{}: {}", issue.code, issue.message));
    }

    let bitmap = engine::render_bitmap(&prepared, &resolved.images)?;
    let format_name = job.format.as_deref().or(manifest.format.as_deref());
    let quality = job.quality.or(manifest.quality).unwrap_or(90);
    let max_bytes = job.max_bytes.or(manifest.max_bytes);
    let output_format = engine::output_format(format_name, &job.out, quality)?;
    engine::write_bitmap(&bitmap, &job.out, output_format, max_bytes)?;

    Ok(fs::metadata(&job.out).map(|meta| meta.len()).unwrap_or(0))
}

pub fn run(manifest_path: &Path) -> Result<BatchReport, String> {
    let started = Instant::now();
    let text = fs::read_to_string(manifest_path)
        .map_err(|e| format!("cannot read manifest {}: {e}", manifest_path.display()))?;
    let manifest: BatchManifest =
        serde_json::from_str(&text).map_err(|e| format!("manifest is not valid JSON: {e}"))?;
    let base = manifest_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let fonts_path = manifest.fonts.as_ref().map(|path| resolve_path(base, path));
    let fonts = engine::load_fonts(fonts_path.as_deref())?;
    let default_root = manifest.root.as_ref().map(|path| resolve_path(base, path));

    let images = engine::ImageCache::default();

    let results: Vec<JobResult> = manifest
        .jobs
        .par_iter()
        .enumerate()
        .map(|(index, job)| {
            let out = job.out.display().to_string();
            match run_job(
                job,
                &manifest,
                base,
                default_root.as_deref(),
                &fonts,
                &images,
            ) {
                Ok(bytes) => JobResult {
                    index,
                    out,
                    ok: true,
                    bytes: Some(bytes),
                    error: None,
                },
                Err(error) => JobResult {
                    index,
                    out,
                    ok: false,
                    bytes: None,
                    error: Some(error),
                },
            }
        })
        .collect();

    let succeeded = results.iter().filter(|result| result.ok).count();
    let failed = results.len() - succeeded;
    Ok(BatchReport {
        ok: failed == 0,
        total: results.len(),
        succeeded,
        failed,
        elapsed_ms: started.elapsed().as_millis(),
        results,
    })
}
