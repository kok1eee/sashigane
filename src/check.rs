use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use takumi::prelude::MeasuredNode;

use crate::engine::{self, Prepared, ResolvedImages};
use crate::fit::{Fit, visible};
use crate::model::Issue;
use crate::template::Substitution;

#[derive(Debug, Serialize)]
pub struct CheckReport {
    pub ok: bool,
    pub template: String,
    pub viewport: [u32; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Metrics>,
    pub fit: Vec<Fit>,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

#[derive(Debug, Serialize)]
pub struct Metrics {
    pub check_ms: u128,
}

pub struct CheckInput<'a> {
    pub template_name: &'a str,
    pub substitution: &'a Substitution,
    pub prepared: &'a Prepared,
    pub resolved: &'a ResolvedImages,
    pub min_font_size: f32,
    pub elapsed_ms: u128,
    pub fit: &'a [Fit],
}

pub fn run_check(input: CheckInput<'_>) -> Result<CheckReport, String> {
    let mut errors = input.substitution.errors.clone();
    errors.extend(input.resolved.issues.iter().cloned());

    let mut warnings = input.substitution.warnings.clone();
    warnings.extend(font_too_small(
        &input.prepared.css,
        &input.substitution.html,
        input.min_font_size,
    ));

    for ch in engine::uncovered_glyphs(input.prepared, &input.resolved.images)? {
        if ch.is_whitespace() {
            continue;
        }
        let mut issue = Issue::new(
            "uncovered_glyph",
            format!("no registered font draws '{ch}'"),
        )
        .text(ch.to_string());
        if let Some(slot) = slot_for_char(&input.substitution.slot_values, ch) {
            issue = issue.slot(slot);
        }
        errors.push(issue);
    }

    let tree = engine::measure_tree(input.prepared, &input.resolved.images)?;
    if std::env::var_os("SASHIGANE_DUMP_MEASURE").is_some() {
        eprintln!("{tree:#?}");
    }
    errors.extend(collect_overflows(
        &tree,
        input.prepared.viewport,
        &input.substitution.slot_values,
    ));

    Ok(CheckReport {
        ok: errors.is_empty(),
        template: input.template_name.to_string(),
        viewport: [input.prepared.viewport.0, input.prepared.viewport.1],
        metrics: Some(Metrics {
            check_ms: input.elapsed_ms,
        }),
        fit: input.fit.to_vec(),
        errors,
        warnings,
    })
}

fn slot_for_char(slots: &BTreeMap<String, String>, ch: char) -> Option<String> {
    slots
        .iter()
        .find(|(_, value)| value.contains(ch))
        .map(|(name, _)| name.clone())
}

static FONT_SIZE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)font-size\s*:\s*([0-9]*\.?[0-9]+)px").expect("font-size regex")
});

fn font_too_small(css: &[String], html: &str, min: f32) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut seen = HashSet::new();

    for text in css.iter().map(String::as_str).chain(std::iter::once(html)) {
        for caps in FONT_SIZE_RE.captures_iter(text) {
            let Some(size) = caps.get(1).and_then(|m| m.as_str().parse::<f32>().ok()) else {
                continue;
            };
            if size < min && seen.insert(size.to_bits()) {
                issues.push(
                    Issue::new(
                        "font_too_small",
                        format!("font-size {size}px is below minimum {min}px"),
                    )
                    .size(size),
                );
            }
        }
    }

    issues
}

fn collect_overflows(
    root: &MeasuredNode,
    viewport: (u32, u32),
    slots: &BTreeMap<String, String>,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut seen = HashSet::new();
    walk(root, viewport, slots, &mut issues, &mut seen);
    issues
}

type Bbox = (f32, f32, f32, f32);

fn walk(
    node: &MeasuredNode,
    viewport: (u32, u32),
    slots: &BTreeMap<String, String>,
    issues: &mut Vec<Issue>,
    seen: &mut HashSet<String>,
) {
    let viewport_bbox = (0.0, 0.0, viewport.0 as f32, viewport.1 as f32);
    let node_bbox = transformed_bbox(&node.transform, 0.0, 0.0, node.width, node.height);

    // Text runs are laid out against the content box; the node transform puts the
    // border box in absolute coordinates. Comparing against the border box never
    // false-positives on padding (the run box is shifted left/up by the padding).
    for run in &node.runs {
        if !visible(&run.text) {
            continue;
        }
        let run_bbox = transformed_bbox(&node.transform, run.x, run.y, run.width, run.height);
        let overflows_viewport = outside(run_bbox, viewport_bbox, 0.5);
        // Font metrics shift a run by a few percent of its height, even when it fits.
        let slack = ((run_bbox.3 - run_bbox.1) * 0.05).max(1.0);
        let overflows_node = outside(run_bbox, node_bbox, slack);
        if !overflows_viewport && !overflows_node {
            continue;
        }

        let slot = slot_for_text(&run.text, slots);
        let message = if overflows_viewport {
            "text exceeds viewport"
        } else {
            "text exceeds its box"
        };
        push_overflow(issues, seen, message, slot, run_bbox);
    }

    // Non-text leaf boxes (images, backgrounds) only need the viewport check.
    if node.children.is_empty() && node.width > 0.0 && node.height > 0.0 {
        let has_text = node.runs.iter().any(|run| visible(&run.text));
        if !has_text && outside(node_bbox, viewport_bbox, 0.5) {
            push_overflow(issues, seen, "box exceeds viewport", None, node_bbox);
        }
        return;
    }

    for child in &node.children {
        walk(child, viewport, slots, issues, seen);
    }
}

fn push_overflow(
    issues: &mut Vec<Issue>,
    seen: &mut HashSet<String>,
    message: &str,
    slot: Option<String>,
    bbox: Bbox,
) {
    let key = format!(
        "{}:{}:{:.0}:{:.0}:{:.0}:{:.0}",
        message,
        slot.as_deref().unwrap_or_default(),
        bbox.0,
        bbox.1,
        bbox.2,
        bbox.3
    );
    if !seen.insert(key) {
        return;
    }
    let mut issue = Issue::new("overflow", message).bbox([
        bbox.0.round(),
        bbox.1.round(),
        (bbox.2 - bbox.0).round(),
        (bbox.3 - bbox.1).round(),
    ]);
    if let Some(slot) = slot {
        issue = issue.slot(slot);
    }
    issues.push(issue);
}

fn outside(inner: Bbox, outer: Bbox, eps: f32) -> bool {
    inner.0 < outer.0 - eps
        || inner.1 < outer.1 - eps
        || inner.2 > outer.2 + eps
        || inner.3 > outer.3 + eps
}

/// Absolute axis-aligned bounding box of a local rectangle under `matrix`.
pub(crate) fn transformed_bbox(matrix: &[f32; 6], x: f32, y: f32, w: f32, h: f32) -> Bbox {
    let corners = [(x, y), (x + w, y), (x, y + h), (x + w, y + h)];
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for (cx, cy) in corners {
        let tx = matrix[0] * cx + matrix[2] * cy + matrix[4];
        let ty = matrix[1] * cx + matrix[3] * cy + matrix[5];
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }

    (min_x, min_y, max_x, max_y)
}

fn slot_for_text(text: &str, slots: &BTreeMap<String, String>) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    for (name, value) in slots {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if value == text || value.contains(text) || text.contains(value) {
            return Some(name.clone());
        }
    }
    None
}
