//! `data-fit-*`: choose each slot's font size so its text fits a box.
//!
//! Attributes on a `data-slot` element (sizes in px, measured on the text's line
//! box after CSS transforms; strokes and shadows are not counted):
//! `data-fit-width`, `data-fit-height`, `data-fit-min` (default 10),
//! `data-fit-grow` (also enlarge, up to `data-fit-max`, default 2x the CSS size),
//! and `data-fit-group` (members share one size; `data-fit-height` then limits
//! the sum of their line heights). Without grow the CSS size is the upper limit.
//! `data-fit-break` (with `white-space: pre`) splits the text in two lines when
//! that allows a larger size.
//! Any numeric `data-fit-*` attribute may be overridden while another slot is
//! filled: `data-fit-width--shop2="600"` applies when `shop2` has visible text.
//! `data-fit-fill="W"` enlarges a unit with one visible slot until it is W px
//! wide (up to `data-fit-max`); it never shrinks text on account of W.

use std::collections::BTreeMap;

use serde::Serialize;
use takumi::prelude::MeasuredNode;

use crate::check::transformed_bbox;
use crate::derive;

/// Whitespace or zero-width characters only: no visible text.
pub fn visible(text: &str) -> bool {
    !text
        .trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')
        })
        .is_empty()
}
use crate::engine::{self, Prepared, ResolvedImages};
use crate::model::Issue;
use crate::template::{
    Substitution, apply_slots, measured_layers, set_font_sizes, slot_attributes,
};

const DEFAULT_MIN: u32 = 10;
/// Warn when the solved size is below this share of the CSS size.
const SHRINK_WARN_RATIO: f32 = 0.7;
/// Size used to recover the CSS font size from measured line heights.
const PROBE_SIZE: u32 = 100;

#[derive(Debug, Clone, Serialize)]
pub struct Fit {
    pub slot: String,
    pub size: u32,
    pub base: f32,
    /// Drawn width of this slot's text at `size`.
    pub width: f32,
}

#[derive(Default)]
struct Unit {
    slots: Vec<String>,
    width: Option<f32>,
    height: Option<f32>,
    min: Option<u32>,
    max: Option<u32>,
    grow: bool,
    breakable: bool,
    fill: Option<f32>,
}

fn units(html: &str, values: &BTreeMap<String, String>) -> Result<Vec<Unit>, String> {
    let mut units: Vec<(String, Unit)> = Vec::new();
    for (slot, attrs) in slot_attributes(html) {
        let number = |name: &str| -> Result<Option<f32>, String> {
            let prefix = format!("{name}--");
            let conditional = attrs.iter().find(|(key, _)| {
                key.strip_prefix(&prefix)
                    .is_some_and(|other| values.get(other).is_some_and(|v| visible(v)))
            });
            let Some(raw) = conditional.map(|(_, v)| v).or_else(|| attrs.get(name)) else {
                return Ok(None);
            };
            match raw.parse::<f32>() {
                Ok(v) if v.is_finite() && v > 0.0 => Ok(Some(v)),
                _ => Err(format!("slot '{slot}': {name} must be a positive number")),
            }
        };
        let width = number("data-fit-width")?;
        let height = number("data-fit-height")?;
        if width.is_none() && height.is_none() && !attrs.contains_key("data-fit-group") {
            continue;
        }
        let min = number("data-fit-min")?.map(|v| v as u32);
        let max = number("data-fit-max")?.map(|v| v as u32);
        let key = attrs
            .get("data-fit-group")
            .map_or_else(|| format!("slot:{slot}"), |g| format!("group:{g}"));
        let at = match units.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                units.push((key, Unit::default()));
                units.len() - 1
            }
        };
        let unit = &mut units[at].1;
        // The first member that states a limit sets it for the group.
        unit.width = unit.width.or(width);
        unit.height = unit.height.or(height);
        unit.min = unit.min.or(min);
        unit.max = unit.max.or(max);
        unit.fill = unit.fill.or(number("data-fit-fill")?);
        // An empty member still states the group's limit; only its text is absent.
        if values.get(&slot).is_some_and(|v| visible(v)) {
            unit.slots.push(slot);
        }
        unit.grow |= attrs.contains_key("data-fit-grow");
        unit.breakable |= attrs.contains_key("data-fit-break");
    }
    Ok(units
        .into_iter()
        .map(|(_, unit)| unit)
        .filter(|unit| !unit.slots.is_empty() && (unit.width.is_some() || unit.height.is_some()))
        .collect())
}

/// (text, line top, left, width, height) of one visible run.
type Run = (String, f32, f32, f32, f32);

fn runs(node: &MeasuredNode, out: &mut Vec<Run>) {
    for run in &node.runs {
        if visible(&run.text) {
            let (x1, y1, x2, y2) =
                transformed_bbox(&node.transform, run.x, run.y, run.width, run.height);
            out.push((run.text.clone(), y1, x1, x2 - x1, (y2 - y1).max(0.0)));
        }
    }
    for child in &node.children {
        runs(child, out);
    }
}

/// Render-free measurement of one slot: (text width, text height).
struct Probe<'a> {
    /// The template with only the measured layer of each slot.
    measured: String,
    prepared: &'a mut Prepared,
    resolved: &'a ResolvedImages,
    /// Every slot mapped to an empty string.
    blank: BTreeMap<String, String>,
    static_runs: Vec<Run>,
}

impl Probe<'_> {
    fn measure_runs(
        &mut self,
        data: &BTreeMap<String, String>,
        sizes: &BTreeMap<String, u32>,
    ) -> Result<Vec<Run>, String> {
        let html = apply_slots(&set_font_sizes(&self.measured, sizes), data).html;
        self.prepared.set_html(&html)?;
        let tree = engine::measure_tree(self.prepared, &self.resolved.images)?;
        let mut out = Vec::new();
        runs(&tree, &mut out);
        Ok(out)
    }

    fn slot(&mut self, slot: &str, value: &str, size: Option<u32>) -> Result<(f32, f32), String> {
        let mut data = self.blank.clone();
        data.insert(slot.to_string(), value.to_string());
        let sizes = size
            .map(|size| BTreeMap::from([(slot.to_string(), size)]))
            .unwrap_or_default();
        let mut found = self.measure_runs(&data, &sizes)?;
        for fixed in &self.static_runs {
            if let Some(at) = found.iter().position(|run| run.0 == fixed.0) {
                found.remove(at);
            }
        }
        // A line is as wide as the span of its runs, so margins between them count.
        // Lines add up in height; runs of different sizes on one line overlap
        // vertically.
        found.sort_by(|x, y| x.1.total_cmp(&y.1));
        let (mut width, mut height) = (0.0f32, 0.0f32);
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        let (mut top, mut bottom) = (0.0f32, f32::MIN);
        for (_, y, x, w, h) in found {
            if y + h / 2.0 > bottom {
                if bottom > top {
                    height += bottom - top;
                }
                (left, right, top, bottom) = (x, x, y, y);
            }
            left = left.min(x);
            right = right.max(x + w);
            width = width.max(right - left);
            bottom = bottom.max(y + h);
        }
        if bottom > top {
            height += bottom - top;
        }
        Ok((width, height))
    }
}

/// Solve every `data-fit-*` slot. Returns the HTML with the chosen font sizes
/// (before slot substitution), the sizes, and leaves `prepared` to be reparsed.
pub fn solve(
    html: &str,
    substitution: &mut Substitution,
    prepared: &mut Prepared,
    resolved: &ResolvedImages,
) -> Result<Vec<Fit>, String> {
    let values = substitution.slot_values.clone();
    let units = units(html, &values)?;
    if units.is_empty() {
        return Ok(Vec::new());
    }
    let blank: BTreeMap<String, String> =
        values.keys().map(|k| (k.clone(), String::new())).collect();
    let mut probe = Probe {
        measured: measured_layers(html),
        prepared,
        resolved,
        blank: blank.clone(),
        static_runs: Vec::new(),
    };
    probe.static_runs = probe.measure_runs(&blank, &BTreeMap::new())?;

    let mut fits = Vec::new();
    for unit in units {
        let first = unit.slots[0].clone();
        let mut best = size_unit(&mut probe, &unit, &values)?;
        if unit.breakable
            && unit.slots.len() == 1
            && let Some(two) = derive::break_candidate(&values[&first])
        {
            let mut broken = values.clone();
            broken.insert(first.clone(), two.clone());
            let other = size_unit(&mut probe, &unit, &broken)?;
            let rank = |s: &Option<Solved>| s.as_ref().map(|s| (s.fits, s.size));
            if rank(&other) > rank(&best) {
                best = other;
                substitution.slot_values.insert(first.clone(), two);
            }
        }
        let Some(Solved {
            size,
            base,
            fits: ok,
        }) = best
        else {
            continue;
        };
        if !ok {
            substitution.errors.push(
                Issue::new(
                    "fit_overflow",
                    format!("text does not fit even at the minimum size {size}px"),
                )
                .slot(first),
            );
        }
        for slot in unit.slots {
            if (size as f32) < base * SHRINK_WARN_RATIO {
                substitution.warnings.push(
                    Issue::new("fit_shrunk", format!("shrunk to {size}px from {base:.0}px"))
                        .slot(slot.clone())
                        .size(size as f32),
                );
            }
            let text = &substitution.slot_values[&slot];
            let width = probe.slot(&slot, text, Some(size))?.0;
            fits.push(Fit {
                slot,
                size,
                base,
                width,
            });
        }
    }

    Ok(fits)
}

struct Solved {
    size: u32,
    base: f32,
    /// False when even the minimum size overflows.
    fits: bool,
}

/// The largest size at which the unit's text fits; `None` if nothing is drawn.
fn size_unit(
    probe: &mut Probe<'_>,
    unit: &Unit,
    values: &BTreeMap<String, String>,
) -> Result<Option<Solved>, String> {
    let first = &unit.slots[0];
    let css_height = probe.slot(first, &values[first], None)?.1;
    let probe_height = probe.slot(first, &values[first], Some(PROBE_SIZE))?.1;
    if probe_height <= 0.0 {
        return Ok(None);
    }
    // The reference for "shrunk too far" never exceeds what the unit may use.
    let base = (PROBE_SIZE as f32 * css_height / probe_height)
        .min(unit.max.map_or(f32::MAX, |max| max as f32));
    let min = unit.min.unwrap_or(DEFAULT_MIN);
    let mut upper = if unit.grow {
        unit.max.unwrap_or((base * 2.0).round() as u32)
    } else {
        (base.round() as u32).min(unit.max.unwrap_or(u32::MAX))
    }
    .max(min);
    if let Some(fill) = unit.fill.filter(|_| unit.slots.len() == 1) {
        let (width, _) = probe.slot(first, &values[first], Some(upper))?;
        if width > 0.0 && width < fill {
            let filled = (upper as f32 * fill / width).round() as u32;
            upper = filled.min(unit.max.unwrap_or(u32::MAX)).max(upper);
        }
    }

    let mut fits_at = |size: u32| -> Result<bool, String> {
        let mut total_height = 0.0;
        for slot in &unit.slots {
            let (w, h) = probe.slot(slot, &values[slot], Some(size))?;
            if unit.width.is_some_and(|limit| w > limit + 0.5) {
                return Ok(false);
            }
            total_height += h;
        }
        Ok(unit.height.is_none_or(|limit| total_height <= limit + 0.5))
    };

    let (size, fits) = if fits_at(upper)? {
        (upper, true)
    } else if !fits_at(min)? {
        (min, false)
    } else {
        let (mut lo, mut hi) = (min, upper);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if fits_at(mid)? {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo, true)
    };
    Ok(Some(Solved { size, base, fits }))
}
