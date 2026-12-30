use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::fit::visible;
use crate::model::Issue;

/// A template with its `data-slot` elements filled in from the data map.
#[derive(Debug, Default)]
pub struct Substitution {
    pub html: String,
    /// The effective text of each slot (data value, or the default text inside the element).
    pub slot_values: BTreeMap<String, String>,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

static SLOT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<([a-z][a-z0-9-]*)\b([^>]*\bdata-slot\s*=\s*"([^"]+)"[^>]*)>(.*?)</"#)
        .expect("slot regex")
});

/// `<img data-slot-src="name">`: the value is the image path.
static IMG_SLOT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<img\b([^>]*?\bdata-slot-src\s*=\s*"([^"]+)"[^>]*?)(\s*/?)>"#)
        .expect("image slot regex")
});

/// `<div data-slot-images="name"></div>`: the value is `class=path,class=path`.
static IMG_LIST_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(<[a-z][a-z0-9-]*\b[^>]*?\bdata-slot-images\s*=\s*"([^"]+)"[^>]*)>\s*</"#)
        .expect("image list regex")
});

static ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)([a-z][a-z0-9_-]*)(?:\s*=\s*"([^"]*)")?"#).expect("attribute regex")
});

static LAYERS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bdata-layers\s*=\s*"([^"]*)""#).expect("layers regex"));

static SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bdata-split\s*=\s*"digits""#).expect("split regex"));
static EACH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bdata-split\s*=\s*"digits-each""#).expect("each regex"));
static CHARS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bdata-split\s*=\s*"chars""#).expect("chars regex"));

static RUN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?<digit>\d+)|(?<paren>[（(][^)）]*[)）])|(?<text>[^\d（(]+|.)")
        .expect("run regex")
});

/// Wrap each character so CSS can stack them (vertical text).
fn split_chars(value: &str) -> String {
    value
        .chars()
        .map(|c| format!("<span data-char>{}</span>", escape_html(&c.to_string())))
        .collect()
}

/// Like `split_runs`, but one span per digit, tagged so CSS can trim its bearings.
fn split_each_digit(value: &str) -> String {
    DIGITS_RE
        .replace_all(&split_runs(value), |caps: &regex::Captures<'_>| {
            caps[1]
                .chars()
                .map(|c| format!("<span data-run=\"digit\" data-digit=\"{c}\">{c}</span>"))
                .collect::<String>()
        })
        .into_owned()
}

static DIGITS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<span data-run="digit">(\d+)</span>"#).expect("digits regex"));

/// Wrap digit runs, parenthesized parts, and the rest so CSS can size them apart.
fn split_runs(value: &str) -> String {
    RUN_RE
        .captures_iter(value)
        .map(|caps| {
            let kind = if caps.name("digit").is_some() {
                "digit"
            } else if caps.name("paren").is_some() {
                "paren"
            } else {
                "text"
            };
            format!("<span data-run=\"{kind}\">{}</span>", escape_html(&caps[0]))
        })
        .collect()
}

static BODY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<body\b").expect("body regex"));

/// Keep only the last (topmost) of each `data-layers`, so fit counts the text once.
pub fn measured_layers(html: &str) -> String {
    LAYERS_RE
        .replace_all(html, |caps: &regex::Captures<'_>| {
            let top = caps[1].split_whitespace().last().unwrap_or("");
            format!("data-layers=\"{top}\"")
        })
        .into_owned()
}

/// The attributes of every `data-slot` element, in document order.
pub fn slot_attributes(html: &str) -> Vec<(String, BTreeMap<String, String>)> {
    SLOT_RE
        .captures_iter(html)
        .map(|caps| {
            let attrs = ATTR_RE
                .captures_iter(&caps[2])
                .map(|a| {
                    let value = a.get(2).map_or("", |m| m.as_str()).trim();
                    (a[1].to_ascii_lowercase(), value.to_string())
                })
                .collect();
            (caps[3].trim().to_string(), attrs)
        })
        .collect()
}

/// Override the font size of the named slot elements with an inline style.
pub fn set_font_sizes(html: &str, sizes: &BTreeMap<String, u32>) -> String {
    SLOT_RE
        .replace_all(html, |caps: &regex::Captures<'_>| {
            let whole = &caps[0];
            let Some(size) = sizes.get(caps[3].trim()) else {
                return whole.to_string();
            };
            let attrs = &caps[2];
            let styled = ATTR_RE
                .captures_iter(attrs)
                .find(|a| a[1].eq_ignore_ascii_case("style"))
                .and_then(|a| a.get(2));
            let attrs = match styled {
                Some(value) => format!(
                    "{};font-size:{size}px{}",
                    &attrs[..value.end()],
                    &attrs[value.end()..]
                ),
                None => format!("{attrs} style=\"font-size:{size}px\""),
            };
            format!("<{}{attrs}>{}</", &caps[1], &caps[4])
        })
        .into_owned()
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Point image slots at the paths in the data. An empty value marks the element
/// `data-empty` so CSS can hide it.
fn fill_images(
    html: &str,
    data: &BTreeMap<String, String>,
    used: &mut HashSet<String>,
    filled: &mut Vec<String>,
) -> String {
    let mut value_of = |name: &str| {
        let value = data.get(name).map_or("", String::as_str);
        if data.contains_key(name) {
            used.insert(name.to_string());
        }
        if visible(value) && !filled.iter().any(|f| f == name) {
            filled.push(name.to_string());
        }
        value.to_string()
    };
    let out = IMG_SLOT_RE.replace_all(html, |c: &regex::Captures<'_>| {
        let value = value_of(c[2].trim());
        if visible(&value) {
            format!(
                "<img{} src=\"{}\"{}>",
                &c[1],
                escape_html(value.trim()),
                &c[3]
            )
        } else {
            format!("<img{} data-empty{}>", &c[1], &c[3])
        }
    });
    IMG_LIST_RE
        .replace_all(&out, |c: &regex::Captures<'_>| {
            let items: String = value_of(c[2].trim())
                .split(',')
                .filter_map(|item| item.split_once('='))
                .filter(|(_, path)| visible(path))
                .map(|(class, path)| {
                    format!(
                        "<img class=\"{}\" src=\"{}\">",
                        escape_html(class.trim()),
                        escape_html(path.trim())
                    )
                })
                .collect();
            if items.is_empty() {
                format!("{} data-empty></", &c[1])
            } else {
                format!("{}>{items}</", &c[1])
            }
        })
        .into_owned()
}

/// Replace the text of every `data-slot="name"` element with the data value.
///
/// Slot elements must contain plain text only: no nested tags. Data values are
/// HTML-escaped before insertion, so they can never inject markup.
pub fn apply_slots(html: &str, data: &BTreeMap<String, String>) -> Substitution {
    let mut out = String::with_capacity(html.len());
    let mut sub = Substitution::default();
    let mut used: HashSet<String> = HashSet::new();
    let mut filled: Vec<String> = Vec::new();
    let mut last = 0usize;
    let html = &fill_images(html, data, &mut used, &mut filled);

    for caps in SLOT_RE.captures_iter(html) {
        let Some(whole) = caps.get(0) else { continue };
        out.push_str(&html[last..whole.start()]);

        let tag = caps.get(1).map(|m| m.as_str()).unwrap_or("span");
        let attrs = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let slot = caps
            .get(3)
            .map(|m| m.as_str().trim())
            .unwrap_or("")
            .to_string();
        let inner = caps.get(4).map(|m| m.as_str()).unwrap_or("");

        out.push('<');
        out.push_str(tag);
        out.push_str(attrs);

        // A whitespace-only value is rendered as empty, matching fit.
        let shown = visible(data.get(&slot).map_or(inner, String::as_str));
        if shown {
            filled.push(slot.clone());
        } else {
            out.push_str(" data-empty");
        }
        out.push('>');

        if let Some(value) = data.get(&slot) {
            used.insert(slot.clone());
            if shown {
                let text = if SPLIT_RE.is_match(attrs) {
                    split_runs(value)
                } else if EACH_RE.is_match(attrs) {
                    split_each_digit(value)
                } else if CHARS_RE.is_match(attrs) {
                    split_chars(value)
                } else {
                    escape_html(value)
                };
                match LAYERS_RE.captures(attrs) {
                    Some(layers) => {
                        for name in layers[1].split_whitespace() {
                            out.push_str(&format!(
                                "<span data-layer=\"{}\">{text}</span>",
                                escape_html(name)
                            ));
                        }
                    }
                    None => out.push_str(&text),
                }
            }
            sub.slot_values.insert(slot, value.clone());
        } else if inner.trim().is_empty() {
            sub.errors.push(
                Issue::new("slot_missing", "no data value and no default text").slot(slot.clone()),
            );
            sub.slot_values.insert(slot, String::new());
        } else {
            sub.warnings.push(
                Issue::new(
                    "slot_default_used",
                    "data value missing; template default is used",
                )
                .slot(slot.clone()),
            );
            out.push_str(inner);
            sub.slot_values.insert(slot, inner.to_string());
        }

        out.push_str("</");
        last = whole.end();
    }

    out.push_str(&html[last..]);
    // Lets CSS react to other slots: body[data-filled~="shop2"] .shop { ... }
    let names = escape_html(&filled.join(" "));
    sub.html = BODY_RE
        .replace(&out, |caps: &regex::Captures<'_>| {
            format!("{} data-filled=\"{names}\"", &caps[0])
        })
        .into_owned();

    for key in data.keys() {
        if !used.contains(key) {
            sub.warnings.push(
                Issue::new("data_unused", "data key has no matching data-slot element")
                    .key(key.clone()),
            );
        }
    }

    sub
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn replaces_slot_text_and_escapes_markup() {
        let html = r#"<div class="x" data-slot="name">default</div>"#;
        let sub = apply_slots(html, &data(&[("name", "<b>&</b>")]));
        assert!(sub.html.contains("&lt;b&gt;&amp;&lt;/b&gt;"));
        assert!(sub.errors.is_empty());
        assert_eq!(sub.slot_values["name"], "<b>&</b>");
    }

    #[test]
    fn image_slots_take_paths_from_the_data() {
        let html = r#"<body><img class="s" data-slot-src="star"><img data-slot-src="none"><div data-slot-images="num"></div><i data-slot-images="gone"> </i></body>"#;
        let sub = apply_slots(
            html,
            &data(&[
                ("star", "stars/a\"b.png"),
                ("num", "int=n/1.png, dec=n/2.png"),
            ]),
        );
        assert_eq!(
            sub.html,
            r#"<body data-filled="star num"><img class="s" data-slot-src="star" src="stars/a&quot;b.png"><img data-slot-src="none" data-empty><div data-slot-images="num"><img class="int" src="n/1.png"><img class="dec" src="n/2.png"></div><i data-slot-images="gone" data-empty></i></body>"#
        );
        assert!(sub.warnings.is_empty() && sub.errors.is_empty());
    }

    #[test]
    fn invisible_value_renders_empty() {
        let html = r#"<div data-slot="a"></div><div data-slot="b">x</div>"#;
        let sub = apply_slots(html, &data(&[("a", "\u{200b}"), ("b", " ")]));
        assert_eq!(
            sub.html,
            r#"<div data-slot="a" data-empty></div><div data-slot="b" data-empty></div>"#
        );
    }

    #[test]
    fn font_size_override_keeps_existing_style() {
        let html = r#"<i data-slot="a" style="color:red">x</i><i data-slot="b">y</i>"#;
        let out = set_font_sizes(html, &BTreeMap::from([("a".into(), 20), ("b".into(), 30)]));
        assert_eq!(
            out,
            r#"<i data-slot="a" style="color:red;font-size:20px">x</i><i data-slot="b" style="font-size:30px">y</i>"#
        );
    }

    #[test]
    fn layers_repeat_the_text_once_per_name() {
        let html = r#"<div data-slot="a" data-layers="edge fill"></div>"#;
        let sub = apply_slots(html, &data(&[("a", "<x>")]));
        assert_eq!(
            sub.html,
            r#"<div data-slot="a" data-layers="edge fill"><span data-layer="edge">&lt;x&gt;</span><span data-layer="fill">&lt;x&gt;</span></div>"#
        );
        assert_eq!(
            measured_layers(html),
            r#"<div data-slot="a" data-layers="fill"></div>"#
        );
    }

    #[test]
    fn marks_empty_slots_and_lists_filled_ones() {
        let html =
            r#"<body class="x"><p data-slot="a"></p><p data-slot="b" data-layers="f"></p></body>"#;
        let sub = apply_slots(html, &data(&[("a", "1"), ("b", "\u{200b}")]));
        assert_eq!(
            sub.html,
            r#"<body data-filled="a" class="x"><p data-slot="a">1</p><p data-slot="b" data-layers="f" data-empty></p></body>"#
        );
    }

    #[test]
    fn splits_each_digit() {
        let html = r#"<p data-slot="d" data-split="digits-each"></p>"#;
        let sub = apply_slots(html, &data(&[("d", "10日")]));
        assert_eq!(
            sub.html,
            concat!(
                r#"<p data-slot="d" data-split="digits-each">"#,
                r#"<span data-run="digit" data-digit="1">1</span>"#,
                r#"<span data-run="digit" data-digit="0">0</span>"#,
                r#"<span data-run="text">日</span></p>"#
            )
        );
    }

    #[test]
    fn splits_chars_for_vertical_text() {
        let html = r#"<p data-slot="d" data-split="chars"></p>"#;
        let sub = apply_slots(html, &data(&[("d", "金<")]));
        assert_eq!(
            sub.html,
            r#"<p data-slot="d" data-split="chars"><span data-char>金</span><span data-char>&lt;</span></p>"#
        );
    }

    #[test]
    fn splits_digits_and_parentheses() {
        let html = r#"<p data-slot="d" data-split="digits"></p>"#;
        let sub = apply_slots(html, &data(&[("d", "7月(水)<")]));
        assert_eq!(
            sub.html,
            concat!(
                r#"<p data-slot="d" data-split="digits"><span data-run="digit">7</span>"#,
                r#"<span data-run="text">月</span><span data-run="paren">(水)</span>"#,
                r#"<span data-run="text">&lt;</span></p>"#
            )
        );
    }

    #[test]
    fn reports_missing_slot_without_default() {
        let html = r#"<div data-slot="empty"></div>"#;
        let sub = apply_slots(html, &data(&[]));
        assert_eq!(sub.errors.len(), 1);
        assert_eq!(sub.errors[0].code, "slot_missing");
    }

    #[test]
    fn reports_unused_data_key() {
        let html = r#"<div data-slot="a">x</div>"#;
        let sub = apply_slots(html, &data(&[("a", "1"), ("extra", "2")]));
        assert!(
            sub.warnings
                .iter()
                .any(|w| w.code == "data_unused" && w.key.as_deref() == Some("extra"))
        );
    }
}
