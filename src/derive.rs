//! Values computed before substitution: date reformatting (`data-format`,
//! `data-from`), date artwork (`<img data-art="dir">`), and the two-line
//! candidate used by `data-fit-break`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::fit::visible;
use crate::template::{escape_html, slot_attributes};

static MONTH_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2})\s*月\s*(\d{1,2})\s*日").expect("month-day regex"));
static WEEKDAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(（]([月火水木金土日])").expect("weekday regex"));
static TRAILING_WEEKDAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*[(（][月火水木金土日](?:・?祝)?[)）]\s*$").expect("trailing weekday regex")
});
static ART_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<img\b[^>]*?\bdata-art\s*=\s*"([^"]+)""#).expect("art regex")
});

const WEEKDAYS: &str = "月火水木金土日";
const WEEKDAYS_EN: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

fn weekday_index(ch: char) -> Option<usize> {
    WEEKDAYS.chars().position(|w| w == ch)
}

/// `None` when the text has nothing the format can read.
fn format(name: &str, text: &str) -> Result<Option<String>, String> {
    let weekday = || {
        WEEKDAY
            .captures(text)
            .and_then(|c| c[1].chars().next())
            .and_then(weekday_index)
    };
    Ok(match name {
        "no-weekday" => Some(TRAILING_WEEKDAY.replace(text, "").into_owned()),
        "month.day" => MONTH_DAY.captures(text).map(|c| {
            let number = |i: usize| c[i].parse::<u32>().unwrap_or_default();
            format!("{}.{}", number(1), number(2))
        }),
        "weekday-en" => weekday().map(|i| WEEKDAYS_EN[i].to_string()),
        "weekday-jp" => {
            weekday().and_then(|i| WEEKDAYS.chars().nth(i).map(|ch| format!("【{ch}曜日】")))
        }
        other => return Err(format!("unknown data-format '{other}'")),
    })
}

/// Apply `data-format` slots. A slot reading another key (`data-from`) keeps a
/// value the caller passed; one reading its own key is rewritten in place.
pub fn derive(
    html: &str,
    data: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = data.clone();
    for (slot, attrs) in slot_attributes(html) {
        let Some(name) = attrs.get("data-format") else {
            continue;
        };
        let from = attrs.get("data-from").unwrap_or(&slot);
        if from != &slot && data.get(&slot).is_some_and(|v| visible(v)) {
            continue;
        }
        let source = data.get(from).map_or("", String::as_str);
        match format(name, source)? {
            Some(value) => out.insert(slot, value),
            // Unreadable text stays as typed in its own slot and blanks a derived one.
            None if from == &slot => continue,
            None => out.insert(slot, String::new()),
        };
    }
    Ok(out)
}

/// Point every `<img data-art="dir">` at `dir/*/*MMDD_ddd.png` for the data's
/// `date` and `weekday`, taking the newest year. A match adds `data-art` to
/// `<body>` so CSS can hide the text it replaces.
pub fn date_art(html: &str, data: &BTreeMap<String, String>, root: &Path) -> String {
    let Some(dir) = ART_RE.captures(html).map(|c| c[1].to_string()) else {
        return html.to_string();
    };
    // Relative to the root, which is how asset paths are resolved later.
    let found = find_art(&root.join(&dir), data).map(|found| format!("{dir}/{}", found.display()));
    let out = ART_RE.replace(html, |c: &regex::Captures<'_>| match &found {
        Some(path) => format!("{} src=\"{}\"", &c[0], escape_html(path)),
        None => format!("{} data-empty", &c[0]),
    });
    if found.is_none() {
        return out.into_owned();
    }
    out.replacen("<body", "<body data-art", 1)
}

fn find_art(dir: &Path, data: &BTreeMap<String, String>) -> Option<std::path::PathBuf> {
    let date = MONTH_DAY.captures(data.get("date")?)?;
    let weekday = weekday_index(data.get("weekday")?.chars().next()?)?;
    let suffix = format!(
        "{:02}{:02}_{}.png",
        date[1].parse::<u32>().ok()?,
        date[2].parse::<u32>().ok()?,
        WEEKDAYS_EN[weekday].to_ascii_lowercase()
    );
    // Names are YYYYMMDD_ddd.png. The weekday already pins the year in practice.
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|year| fs::read_dir(year.path()).ok())
        .flatten()
        .filter_map(Result::ok)
        .filter(|file| {
            let name = file.file_name();
            let name = name.to_string_lossy();
            name.len() == suffix.len() + 4 && name.ends_with(&suffix)
        })
        .max_by_key(std::fs::DirEntry::file_name)
        .and_then(|file| file.path().strip_prefix(dir).ok().map(Path::to_path_buf))
}

/// Company forms that get their own line.
const LEGAL_FORMS: [&str; 15] = [
    "一般社団法人",
    "一般財団法人",
    "公益社団法人",
    "公益財団法人",
    "特定非営利活動法人",
    "NPO法人",
    "株式会社",
    "合同会社",
    "有限会社",
    "合資会社",
    "合名会社",
    "（株）",
    "(株)",
    "（有）",
    "(有)",
];

/// Split one line in two: at a company form, else the space nearest the middle,
/// else the middle character. `None` for short or already broken text.
pub fn break_candidate(text: &str) -> Option<String> {
    let text = text.trim();
    let chars: Vec<char> = text.chars().collect();
    if text.contains('\n') || chars.len() < 4 {
        return None;
    }
    for form in LEGAL_FORMS {
        if let Some(rest) = text.strip_prefix(form).filter(|r| !r.is_empty()) {
            return Some(format!("{form}\n{}", rest.trim()));
        }
        if let Some(rest) = text.strip_suffix(form).filter(|r| !r.is_empty()) {
            return Some(format!("{}\n{form}", rest.trim()));
        }
    }
    let middle = chars.len() as f32 / 2.0;
    let space = chars
        .iter()
        .enumerate()
        .filter(|(_, ch)| matches!(ch, ' ' | '\u{3000}'))
        .min_by(|a, b| {
            (a.0 as f32 - middle)
                .abs()
                .total_cmp(&(b.0 as f32 - middle).abs())
        })
        .map(|(i, _)| (i, i + 1));
    let (end, start) = space.unwrap_or((chars.len().div_ceil(2), chars.len().div_ceil(2)));
    let line = |part: &[char]| part.iter().collect::<String>().trim().to_string();
    Some(format!(
        "{}\n{}",
        line(&chars[..end]),
        line(&chars[start..])
    ))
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
    fn splits_a_date_into_parts() {
        let html = r#"<p data-slot="date" data-format="month.day"></p>
            <p data-slot="en" data-from="date" data-format="weekday-en"></p>
            <p data-slot="jp" data-from="date" data-format="weekday-jp"></p>"#;
        let out = derive(html, &data(&[("date", "7月01日(水)")])).unwrap();
        assert_eq!(
            out,
            data(&[("date", "7.1"), ("en", "WED"), ("jp", "【水曜日】")])
        );

        let out = derive(html, &data(&[("date", "来週"), ("en", "SUN")])).unwrap();
        assert_eq!(out, data(&[("date", "来週"), ("en", "SUN"), ("jp", "")]));
    }

    #[test]
    fn drops_only_a_trailing_weekday() {
        let html = r#"<p data-slot="date" data-format="no-weekday"></p>"#;
        let out = derive(html, &data(&[("date", "7月1日（水・祝）")])).unwrap();
        assert_eq!(out["date"], "7月1日");
    }

    #[test]
    fn picks_the_artwork_for_the_date() {
        let root = std::env::temp_dir().join(format!("sashigane-art-{}", std::process::id()));
        fs::create_dir_all(root.join("art/2027")).unwrap();
        fs::write(root.join("art/2027/20270120_wed.png"), b"").unwrap();
        let html = r#"<body><img data-art="art"></body>"#;

        let hit = date_art(
            html,
            &data(&[("date", "1月20日"), ("weekday", "水")]),
            &root,
        );
        assert!(hit.starts_with("<body data-art>"), "{hit}");
        assert!(hit.contains("20270120_wed.png"), "{hit}");

        let miss = date_art(
            html,
            &data(&[("date", "1月21日"), ("weekday", "水")]),
            &root,
        );
        assert_eq!(miss, r#"<body><img data-art="art" data-empty></body>"#);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn breaks_names_like_a_person_would() {
        assert_eq!(
            break_candidate("株式会社アミューズ").unwrap(),
            "株式会社\nアミューズ"
        );
        assert_eq!(
            break_candidate("アミューズ（株）").unwrap(),
            "アミューズ\n（株）"
        );
        assert_eq!(
            break_candidate("ドン キホーテ本店").unwrap(),
            "ドン\nキホーテ本店"
        );
        assert_eq!(break_candidate("あいうえお").unwrap(), "あいう\nえお");
        assert_eq!(break_candidate("本店"), None);
    }
}
