use std::collections::BTreeSet;

use serde::Deserialize;

/// A JSON layout description shared by all caller repositories.
///
/// Coordinates follow Pillow's `anchor="mm"` convention for text: (x, y) is the
/// center of the text. Boxes use absolute left/top.
#[derive(Debug, Deserialize)]
pub struct LayoutSpec {
    /// Canvas size as `[width, height]` in pixels.
    pub viewport: [u32; 2],
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_weight: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Element {
    Text {
        slot: String,
        x: f32,
        y: f32,
        font_size: f32,
        color: String,
        #[serde(default)]
        stroke_width: f32,
        #[serde(default)]
        stroke_color: Option<String>,
        #[serde(default)]
        width: Option<f32>,
    },
    Box {
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        background: Option<String>,
        #[serde(default)]
        border: Option<String>,
        #[serde(default)]
        border_radius: Option<f32>,
        #[serde(default)]
        box_shadow: Option<String>,
    },
}

fn style_escape(value: &str) -> String {
    value.replace('&', "&amp;").replace('"', "&quot;")
}

fn px(value: f32) -> String {
    format!("{value}px")
}

fn check_viewport(spec: &LayoutSpec) -> Result<(), String> {
    let [width, height] = spec.viewport;
    if width == 0 || height == 0 {
        return Err("layout viewport must have non-zero width and height".to_string());
    }
    if u64::from(width) * u64::from(height) > 64_000_000 {
        return Err("layout viewport exceeds the 64 megapixel limit".to_string());
    }
    Ok(())
}

/// The CSS declarations of one element.
fn element_style(element: &Element, viewport_width: u32) -> Result<String, String> {
    match element {
        Element::Text {
            slot,
            x,
            y,
            font_size,
            color,
            stroke_width,
            stroke_color,
            width: text_width,
        } => {
            if !font_size.is_finite() || *font_size <= 0.0 {
                return Err(format!("text slot '{slot}' has invalid font_size"));
            }
            let line_height = font_size * 1.125;
            let box_width = text_width.unwrap_or(viewport_width as f32);
            let left = x - box_width / 2.0;
            let top = y - line_height / 2.0;

            let mut style = format!(
                "position:absolute;left:{};top:{};width:{};font-size:{};line-height:{};color:{};text-align:center;white-space:nowrap;",
                px(left),
                px(top),
                px(box_width),
                px(*font_size),
                px(line_height),
                color,
            );
            if *stroke_width > 0.0 {
                let stroke = stroke_color.as_deref().unwrap_or("#000000");
                style.push_str(&format!(
                    "-webkit-text-stroke:{} {};paint-order:stroke fill;",
                    px(stroke_width * 2.0),
                    stroke,
                ));
            } else {
                // Reset explicitly so a state without stroke overrides the base rule.
                style.push_str("-webkit-text-stroke:0;");
            }
            Ok(style)
        }
        Element::Box {
            left,
            top,
            width,
            height,
            background,
            border,
            border_radius,
            box_shadow,
        } => {
            let mut style = format!(
                "position:absolute;left:{};top:{};width:{};height:{};",
                px(*left),
                px(*top),
                px(*width),
                px(*height),
            );
            // Optional properties always emit a value, so a state that drops one
            // resets what the base rule set.
            match background {
                Some(background) => style.push_str(&format!("background:{background};")),
                None => style.push_str("background:none;"),
            }
            match border {
                Some(border) => style.push_str(&format!("border:{border};box-sizing:border-box;")),
                None => style.push_str("border:0;"),
            }
            match border_radius {
                Some(radius) => style.push_str(&format!("border-radius:{};", px(*radius))),
                None => style.push_str("border-radius:0;"),
            }
            match box_shadow {
                Some(shadow) => style.push_str(&format!("box-shadow:{shadow};")),
                None => style.push_str("box-shadow:none;"),
            }
            Ok(style)
        }
    }
}

fn slot_name(element: &Element) -> Option<&str> {
    match element {
        Element::Text { slot, .. } => Some(slot),
        Element::Box { .. } => None,
    }
}

/// (class name, slot of a text, CSS declarations)
type Styled<'a> = (String, Option<&'a str>, String);

/// Elements keyed by class name: `t-<slot>` for texts, `b<n>` for boxes.
fn styles(spec: &LayoutSpec) -> Result<Vec<Styled<'_>>, String> {
    let mut boxes = 0;
    spec.elements
        .iter()
        .map(|element| {
            let slot = slot_name(element);
            let class = match slot {
                Some(slot) => {
                    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
                    if slot.is_empty() || !slot.chars().all(plain) {
                        return Err(format!(
                            "slot name '{slot}' must be letters, digits, - or _"
                        ));
                    }
                    format!("t-{slot}")
                }
                None => {
                    boxes += 1;
                    format!("b{}", boxes - 1)
                }
            };
            let style = element_style(element, spec.viewport[0])?;
            if style.contains(['{', '}', '<']) {
                return Err(format!(
                    "element '{class}' has a CSS value with {{, }} or <"
                ));
            }
            Ok((class, slot, style))
        })
        .collect()
}

/// Turn the states of one design (e.g. one, two, and three lines) into a single
/// HTML template. The state with the fewest text slots is the base rule; each
/// other state overrides it while exactly its slots are filled. Everything but
/// the elements (viewport, background, fonts) must agree.
pub fn build_template(specs: &[LayoutSpec]) -> Result<String, String> {
    let Some(first) = specs.first() else {
        return Err("no layout spec given".to_string());
    };
    check_viewport(first)?;
    if specs.iter().any(|s| {
        s.viewport != first.viewport
            || s.background != first.background
            || s.font_family != first.font_family
            || s.font_weight != first.font_weight
    }) {
        return Err("states must share viewport, background, and font".to_string());
    }

    let mut states = specs
        .iter()
        .map(|spec| {
            let elements = styles(spec)?;
            let slots: BTreeSet<&str> = elements.iter().filter_map(|e| e.1).collect();
            Ok((slots, elements))
        })
        .collect::<Result<Vec<_>, String>>()?;
    states.sort_by_key(|(slots, _)| slots.len());
    if (1..states.len()).any(|i| states[..i].iter().any(|s| s.0 == states[i].0)) {
        return Err("two states fill the same slots, so CSS cannot tell them apart".to_string());
    }

    // Slots every state fills (e.g. a date) do not select a state.
    let all: BTreeSet<&str> = states.iter().flat_map(|s| s.0.iter().copied()).collect();
    let varying: Vec<&str> = all
        .iter()
        .copied()
        .filter(|slot| !states.iter().all(|s| s.0.contains(slot)))
        .collect();

    // Keep document order: the fullest state first, then anything only others have.
    let mut order: Vec<Styled<'_>> = Vec::new();
    for (_, elements) in states.iter().rev() {
        let mut after = 0;
        for element in elements {
            match order.iter().position(|o| o.0 == element.0) {
                Some(at) => after = at + 1,
                None => {
                    order.insert(after, element.clone());
                    after += 1;
                }
            }
        }
    }

    // One DOM serves every state, so each state must stack its elements the same way.
    for (_, elements) in &states {
        let mut rest = order.iter();
        if !elements.iter().all(|e| rest.any(|o| o.0 == e.0)) {
            return Err("states stack the same elements in a different order".to_string());
        }
    }

    let [width, height] = first.viewport;
    let family = first.font_family.as_deref().unwrap_or("sans-serif");
    let weight = first.font_weight.as_deref().unwrap_or("400");
    let background = first.background.as_deref();
    if family.contains(['"', '\\', '<', '}'])
        || weight.contains(['<', '}'])
        || background.is_some_and(|b| b.contains(['"', '\\', '<']))
    {
        return Err("font or background name has characters CSS cannot quote".to_string());
    }

    let mut css = format!(
        "html, body {{ margin:0; padding:0; }}\n\
         .canvas {{ position:relative; width:{width}px; height:{height}px; font-family:\"{family}\"; font-weight:{weight}; }}\n"
    );
    let mut body = String::new();
    if let Some(url) = background {
        css.push_str(&format!(
            ".bg {{ position:absolute;left:0;top:0;width:{width}px;height:{height}px;background-image:url(\"{url}\");background-size:{width}px {height}px; }}\n"
        ));
        body.push_str("<div class=\"bg\"></div>\n");
    }

    let base = &states[0].1;
    let style_in = |elements: &[Styled<'_>], class: &str| {
        elements.iter().find(|e| e.0 == class).map(|e| e.2.clone())
    };
    for (class, slot, fallback) in &order {
        // A box the base state lacks stays hidden until a state shows it.
        let style = style_in(base, class).unwrap_or_else(|| match slot {
            Some(_) => fallback.clone(),
            None => "display:none;".to_string(),
        });
        css.push_str(&format!(".{class} {{ {style} }}\n"));
        match slot {
            Some(slot) => body.push_str(&format!(
                "<div class=\"{class}\" data-slot=\"{slot}\"></div>\n"
            )),
            None => body.push_str(&format!("<div class=\"{class}\"></div>\n")),
        }
    }
    for (slots, elements) in &states[1..] {
        let condition: String = varying
            .iter()
            .map(|slot| {
                let has = format!("[data-filled~=\"{slot}\"]");
                if slots.contains(slot) {
                    has
                } else {
                    format!(":not({has})")
                }
            })
            .collect();
        for (class, slot, _) in &order {
            let style = match style_in(elements, class) {
                Some(style) if Some(&style) == style_in(base, class).as_ref() => continue,
                Some(style) if slot.is_none() => format!("display:block;{style}"),
                Some(style) => style,
                // An absent text has no value, so only a box needs hiding.
                None if slot.is_none() => "display:none;".to_string(),
                None => continue,
            };
            css.push_str(&format!("body{condition} .{class} {{ {style} }}\n"));
        }
    }

    Ok(format!(
        "<!DOCTYPE html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<style>\n{css}</style>\n</head>\n<body>\n<div class=\"canvas\">\n{body}</div>\n</body>\n</html>\n"
    ))
}

/// Turn a layout spec into a self-contained HTML document whose texts are
/// `data-slot` elements (filled by the existing slot substitution).
pub fn build_html(spec: &LayoutSpec) -> Result<String, String> {
    check_viewport(spec)?;
    let [width, height] = spec.viewport;

    let family = style_escape(spec.font_family.as_deref().unwrap_or("sans-serif"));
    let weight = style_escape(spec.font_weight.as_deref().unwrap_or("400"));

    let mut elements = String::new();
    if let Some(background) = &spec.background {
        let url = style_escape(background);
        elements.push_str(&format!(
            "<div style=\"position:absolute;left:0;top:0;width:{w}px;height:{h}px;background-image:url(&quot;{url}&quot;);background-size:{w}px {h}px;\"></div>\n",
            w = width,
            h = height,
        ));
    }

    for element in &spec.elements {
        let style = style_escape(&element_style(element, width)?);
        match slot_name(element) {
            Some(slot) => elements.push_str(&format!(
                "<div data-slot=\"{}\" style=\"{style}\"></div>\n",
                style_escape(slot)
            )),
            None => elements.push_str(&format!("<div style=\"{style}\"></div>\n")),
        }
    }

    Ok(format!(
        "<!DOCTYPE html>\n<html lang=\"ja\">\n<head>\n<meta charset=\"utf-8\">\n<style>\n\
html, body {{ margin:0; padding:0; }}\n\
.canvas {{ position:relative; width:{w}px; height:{h}px; font-family:\"{family}\"; font-weight:{weight}; }}\n\
</style>\n</head>\n<body>\n<div class=\"canvas\">\n{elements}</div>\n</body>\n</html>\n",
        w = width,
        h = height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(json: &str) -> LayoutSpec {
        serde_json::from_str(json).expect("layout spec")
    }

    #[test]
    fn text_is_centered_on_xy() {
        let html = build_html(&spec(
            r##"{
              "viewport": [1080, 1920],
              "font_family": "Hiragino Sans W8",
              "background": "bg.jpg",
              "elements": [
                {"type":"text","slot":"date","x":540,"y":1468,"font_size":80,"color":"#fff","stroke_width":4,"stroke_color":"#000"}
              ]
            }"##,
        ))
        .expect("html");
        assert!(html.contains("data-slot=\"date\""));
        assert!(html.contains("left:0px;top:1423px;width:1080px;font-size:80px;line-height:90px"));
        assert!(html.contains("-webkit-text-stroke:8px #000"));
        assert!(html.contains("background-image:url(&quot;bg.jpg&quot;)"));
    }

    #[test]
    fn box_gets_background_border_and_shadow() {
        let html = build_html(&spec(
            r##"{
              "viewport": [1080, 1920],
              "elements": [
                {"type":"box","left":65,"top":1260,"width":950,"height":380,
                 "background":"linear-gradient(red, blue)","border":"3px solid #000",
                 "border_radius":15,"box_shadow":"4px 4px 0 0 #000"}
              ]
            }"##,
        ))
        .expect("html");
        assert!(html.contains("left:65px;top:1260px;width:950px;height:380px"));
        assert!(html.contains("background:linear-gradient(red, blue)"));
        assert!(html.contains("border:3px solid #000;box-sizing:border-box"));
        assert!(html.contains("border-radius:15px"));
        assert!(html.contains("box-shadow:4px 4px 0 0 #000"));
    }

    fn line(slot: &str, y: u32) -> String {
        format!(
            r##"{{"type":"text","slot":"{slot}","x":50,"y":{y},"font_size":10,"color":"#fff"}}"##
        )
    }

    fn state(elements: &[String]) -> LayoutSpec {
        spec(&format!(
            r#"{{"viewport":[100,100],"background":"bg.png","elements":[{}]}}"#,
            elements.join(",")
        ))
    }

    #[test]
    fn states_become_rules_that_match_exactly_their_slots() {
        let one = state(&[line("date", 10), line("line1", 60)]);
        let two = state(&[line("date", 10), line("line1", 40), line("line2", 80)]);
        let html = build_template(&[two, one]).expect("html");
        // The smallest state is the base; `date` is in every state and selects nothing.
        assert!(html.contains(".t-line1 { position:absolute;left:0px;top:54.375px"));
        assert!(html.contains(
            "body[data-filled~=\"line2\"] .t-line1 { position:absolute;left:0px;top:34.375px"
        ));
        assert!(!html.contains("body[data-filled~=\"line2\"] .t-date"));
        let order = |needle: &str| html.find(needle).expect("element");
        assert!(order("data-slot=\"date\"") < order("data-slot=\"line1\""));
        assert!(order("data-slot=\"line1\"") < order("data-slot=\"line2\""));
    }

    #[test]
    fn boxes_of_one_state_are_hidden_elsewhere() {
        let one = state(&[line("a", 10)]);
        let boxed = state(&[
            r#"{"type":"box","left":1,"top":1,"width":2,"height":2}"#.to_string(),
            line("a", 10),
            line("b", 50),
        ]);
        let html = build_template(&[one, boxed]).expect("html");
        assert!(html.contains(".b0 { display:none; }"));
        assert!(html.contains("body[data-filled~=\"b\"] .b0 { display:block;position:absolute"));
    }

    #[test]
    fn states_without_stroke_or_box_decoration_reset_the_base() {
        let stroked = state(&[
            r##"{"type":"text","slot":"a","x":50,"y":60,"font_size":10,"color":"#fff","stroke_width":2}"##.to_string(),
            r##"{"type":"box","left":1,"top":1,"width":2,"height":2,"background":"red","border":"1px solid #000","border_radius":3,"box_shadow":"1px 1px 0 0 #000"}"##.to_string(),
        ]);
        let plain = state(&[
            line("a", 30),
            line("b", 80),
            r#"{"type":"box","left":1,"top":1,"width":2,"height":2}"#.to_string(),
        ]);
        let html = build_template(&[stroked, plain]).expect("html");
        assert!(html.contains("-webkit-text-stroke:0;"));
        assert!(html.contains("background:none;border:0;border-radius:0;box-shadow:none;"));
    }

    #[test]
    fn rejects_states_css_cannot_tell_apart() {
        let a = || state(&[line("a", 10)]);
        assert!(
            build_template(&[a(), a()])
                .unwrap_err()
                .contains("same slots")
        );
        assert!(build_template(&[]).is_err());
        let ab = state(&[line("a", 1), line("b", 2)]);
        let bac = state(&[line("b", 2), line("a", 1), line("c", 3)]);
        assert!(build_template(&[ab, bac]).unwrap_err().contains("order"));
        let other = spec(r#"{"viewport":[200,100],"elements":[]}"#);
        assert!(build_template(&[a(), other]).unwrap_err().contains("share"));
        assert!(build_template(&[state(&[line("a b", 1)])]).is_err());
    }

    #[test]
    fn rejects_empty_viewport() {
        let err = build_html(&spec(r#"{"viewport":[0,1920],"elements":[]}"#)).unwrap_err();
        assert!(err.contains("non-zero"));
    }
}
