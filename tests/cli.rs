use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn examples_dir() -> PathBuf {
    manifest_dir().join("examples")
}

fn example(name: &str) -> String {
    examples_dir().join(name).display().to_string()
}

fn fonts_dir() -> Option<PathBuf> {
    if let Ok(file) = std::env::var("SASHIGANE_TEST_FONT") {
        let path = PathBuf::from(file);
        return path.parent().map(Path::to_path_buf);
    }

    let dir = examples_dir().join("fonts");
    let has_font = fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "ttf" | "otf" | "woff" | "woff2"
                    )
                })
                .unwrap_or(false)
        });
    has_font.then_some(dir)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sashigane-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn sashigane(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sashigane"))
        .args(args)
        .output()
        .expect("run sashigane")
}

fn base_check_args(data: &str, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "check".to_string(),
        example("pop.html"),
        "-d".to_string(),
        data.to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--json".to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    args
}

fn parse_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON: {e}\nstatus: {:?}\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn render_writes_png_with_requested_size() {
    let Some(fonts) = fonts_dir() else {
        eprintln!("skipping: no test font (run scripts/fetch_font.sh)");
        return;
    };
    let dir = temp_dir("render-png");
    let out = dir.join("out.png");

    let output = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        out.display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
    ]);

    assert!(
        output.status.success(),
        "render failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image = image::open(&out).expect("decode rendered PNG");
    assert_eq!((image.width(), image.height()), (1200, 630));
}

#[test]
fn render_defaults_jpeg_from_extension() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("render-jpeg");
    let out = dir.join("out.jpg");

    let output = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        out.display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = fs::read(&out).expect("read jpeg");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "output should be a JPEG");
}

#[test]
fn render_max_bytes_lowers_jpeg_quality() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("max-bytes");
    let base = |out: &str, extra: &[&str]| {
        let mut args = vec![
            "render".to_string(),
            example("pop.html"),
            "-d".to_string(),
            example("data.json"),
            "-o".to_string(),
            dir.join(out).display().to_string(),
            "--viewport".to_string(),
            "1200x630".to_string(),
            "--fonts".to_string(),
            fonts.display().to_string(),
        ];
        args.extend(extra.iter().map(|s| s.to_string()));
        args
    };

    let full = sashigane(&base("full.jpg", &[]));
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let limited = sashigane(&base("limited.jpg", &["--max-bytes", "30000"]));
    assert!(
        limited.status.success(),
        "{}",
        String::from_utf8_lossy(&limited.stderr)
    );

    let full_size = fs::metadata(dir.join("full.jpg")).unwrap().len();
    let limited_size = fs::metadata(dir.join("limited.jpg")).unwrap().len();
    assert!(
        limited_size < full_size,
        "expected limited jpeg ({limited_size}) to be smaller than full jpeg ({full_size})"
    );
    assert!(
        limited_size <= 30000,
        "limited jpeg is {limited_size} bytes"
    );
}

#[test]
fn render_max_bytes_rejects_png() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("max-bytes-png");
    let output = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        dir.join("out.png").display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--max-bytes".to_string(),
        "1000".to_string(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--max-bytes"));
}

#[test]
fn layout_spec_renders_image() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("layout");
    let spec = dir.join("layout.json");
    fs::write(
        &spec,
        r##"{
          "viewport": [1200, 630],
          "font_family": "Noto Sans JP",
          "background": "bg.png",
          "elements": [
            {"type": "box", "left": 10, "top": 10, "width": 200, "height": 40,
             "background": "#112233", "border_radius": 8},
            {"type": "text", "slot": "shop_name", "x": 600, "y": 400,
             "font_size": 44, "color": "#ffffff", "stroke_width": 2, "stroke_color": "#000000"}
          ]
        }"##,
    )
    .unwrap();
    let data = dir.join("data.json");
    fs::write(&data, r#"{"shop_name":"テスト"}"#).unwrap();
    let out = dir.join("out.png");

    let output = sashigane(&[
        "layout".to_string(),
        spec.display().to_string(),
        "-d".to_string(),
        data.display().to_string(),
        "-o".to_string(),
        out.display().to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--root".to_string(),
        examples_dir().display().to_string(),
    ]);
    assert!(
        output.status.success(),
        "layout failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image = image::open(&out).expect("decode layout PNG");
    assert_eq!((image.width(), image.height()), (1200, 630));
}

#[test]
fn batch_renders_all_jobs_with_shared_fonts() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("batch");
    let spec = r##"{
      "viewport": [1200, 630],
      "font_family": "Noto Sans JP",
      "elements": [
        {"type": "text", "slot": "title", "x": 600, "y": 300,
         "font_size": 48, "color": "#ffffff"}
      ]
    }"##;
    let manifest = format!(
        r##"{{
          "fonts": "{}",
          "root": "{}",
          "format": "png",
          "jobs": [
            {{"spec": {spec}, "data": {{"title": "one"}}, "out": "{}"}},
            {{"spec": {spec}, "data": {{"title": "two"}}, "out": "{}"}}
          ]
        }}"##,
        fonts.display(),
        examples_dir().display(),
        dir.join("one.png").display(),
        dir.join("two.png").display()
    );
    let manifest_path = dir.join("manifest.json");
    fs::write(&manifest_path, manifest).unwrap();

    let output = sashigane(&[
        "batch".to_string(),
        manifest_path.display().to_string(),
        "--json".to_string(),
    ]);
    assert!(
        output.status.success(),
        "batch failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["total"], 2);
    assert_eq!(report["succeeded"], 2);
    for name in ["one.png", "two.png"] {
        let image = image::open(dir.join(name)).expect("decode batch output");
        assert_eq!((image.width(), image.height()), (1200, 630));
    }
}

#[test]
fn batch_reports_failed_job_and_keeps_others() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("batch-fail");
    let spec = r##"{
      "viewport": [120, 63],
      "font_family": "Noto Sans JP",
      "background": "does-not-exist.png",
      "elements": [{"type": "text", "slot": "title", "x": 60, "y": 30, "font_size": 12, "color": "#ffffff"}]
    }"##;
    let manifest = format!(
        r##"{{
          "fonts": "{}",
          "root": "{}",
          "jobs": [
            {{"spec": {spec}, "data": {{"title": "bad"}}, "out": "{}"}},
            {{"spec": {spec}, "data": {{"title": "good"}}, "out": "{}", "root": "{}"}}
          ]
        }}"##,
        fonts.display(),
        dir.display(),
        dir.join("bad.png").display(),
        dir.join("good.png").display(),
        examples_dir().display()
    );
    // The good job needs an existing background too; use the real example background.
    let manifest = manifest.replace(
        r#""background": "does-not-exist.png""#,
        r#""background": "bg.png""#,
    );
    let manifest_path = dir.join("manifest.json");
    fs::write(&manifest_path, manifest).unwrap();

    let output = sashigane(&[
        "batch".to_string(),
        manifest_path.display().to_string(),
        "--json".to_string(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["ok"], false);
    assert_eq!(report["succeeded"], 1);
    assert_eq!(report["failed"], 1);
    assert!(dir.join("good.png").is_file());
    assert!(!dir.join("bad.png").is_file());
}

#[test]
fn check_passes_for_fitting_data() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let output = sashigane(&base_check_args(
        &example("data.json"),
        &["--fonts", &fonts.display().to_string()],
    ));

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report = parse_json(&output);
    assert_eq!(report["ok"], true);
    assert_eq!(report["errors"].as_array().unwrap().len(), 0);
    assert_eq!(report["viewport"][0], 1200);
    assert_eq!(report["viewport"][1], 630);
}

#[test]
fn check_flags_overflow_for_long_shop_name() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let output = sashigane(&base_check_args(
        &example("data-long.json"),
        &["--fonts", &fonts.display().to_string()],
    ));

    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    assert_eq!(report["ok"], false);
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors
            .iter()
            .any(|issue| issue["code"] == "overflow" && issue["slot"] == "shop_name"),
        "expected overflow on shop_name, got: {errors:?}"
    );
}

#[test]
fn check_flags_missing_slot_and_unused_data() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let output = sashigane(&base_check_args(
        &example("data-missing.json"),
        &["--fonts", &fonts.display().to_string()],
    ));

    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors
            .iter()
            .any(|issue| issue["code"] == "slot_missing" && issue["slot"] == "date"),
        "expected slot_missing for date, got: {errors:?}"
    );
    let warnings = report["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|issue| issue["code"] == "data_unused" && issue["key"] == "campaign"),
        "expected data_unused for campaign, got: {warnings:?}"
    );
}

#[test]
fn check_flags_uncovered_glyph() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("uncovered");
    let data = dir.join("data.json");
    fs::write(&data, r#"{"shop_name":"テスト🦀","date":"2026.12.28"}"#).unwrap();

    let output = sashigane(&base_check_args(
        &data.display().to_string(),
        &["--fonts", &fonts.display().to_string()],
    ));

    assert_eq!(output.status.code(), Some(1));
    let report = parse_json(&output);
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors.iter().any(|issue| issue["code"] == "uncovered_glyph"
            && issue["slot"] == "shop_name"
            && issue["text"] == "🦀"),
        "expected uncovered_glyph for 🦀, got: {errors:?}"
    );
}

#[test]
fn check_and_render_flag_missing_asset() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("missing-asset");

    let check = sashigane(&base_check_args(
        &example("data.json"),
        &[
            "--fonts",
            &fonts.display().to_string(),
            "--root",
            &dir.display().to_string(),
        ],
    ));
    assert_eq!(check.status.code(), Some(1));
    let report = parse_json(&check);
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors.iter().any(|issue| issue["code"] == "asset_missing"),
        "expected asset_missing, got: {errors:?}"
    );

    let render = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        dir.join("out.png").display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--root".to_string(),
        dir.display().to_string(),
    ]);
    assert_eq!(render.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&render.stderr).contains("missing assets"));
}

#[test]
fn diff_is_zero_against_own_render() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("diff-zero");
    let rendered = dir.join("out.png");

    let render = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        rendered.display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
    ]);
    assert!(
        render.status.success(),
        "{}",
        String::from_utf8_lossy(&render.stderr)
    );

    let diff_out = dir.join("diff.png");
    let diff = sashigane(&[
        "diff".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--ref".to_string(),
        rendered.display().to_string(),
        "--out".to_string(),
        diff_out.display().to_string(),
        "--json".to_string(),
    ]);

    assert_eq!(
        diff.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&diff.stdout)
    );
    let report = parse_json(&diff);
    assert_eq!(report["ok"], true);
    assert_eq!(report["ratio"], 0.0);
    assert!(diff_out.exists());
}

#[test]
fn diff_fails_above_threshold_and_writes_image() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("diff-nonzero");
    let rendered = dir.join("out.png");

    let render = sashigane(&[
        "render".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "-o".to_string(),
        rendered.display().to_string(),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
    ]);
    assert!(render.status.success());

    let diff_out = dir.join("diff.png");
    let diff = sashigane(&[
        "diff".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data-long.json"),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--ref".to_string(),
        rendered.display().to_string(),
        "--out".to_string(),
        diff_out.display().to_string(),
        "--json".to_string(),
    ]);

    assert_eq!(
        diff.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&diff.stdout)
    );
    let report = parse_json(&diff);
    assert_eq!(report["ok"], false);
    assert!(report["ratio"].as_f64().unwrap() > 0.01);
    let diff_image = image::open(&diff_out).expect("decode diff image");
    assert_eq!((diff_image.width(), diff_image.height()), (1200, 630));
}

#[test]
fn diff_size_mismatch_exits_2() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("diff-size");
    let reference = dir.join("small.png");
    image::RgbaImage::new(10, 10).save(&reference).unwrap();

    let diff = sashigane(&[
        "diff".to_string(),
        example("pop.html"),
        "-d".to_string(),
        example("data.json"),
        "--viewport".to_string(),
        "1200x630".to_string(),
        "--fonts".to_string(),
        fonts.display().to_string(),
        "--ref".to_string(),
        reference.display().to_string(),
    ]);

    assert_eq!(diff.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&diff.stderr).contains("size_mismatch"));
}

fn fit_report(name: &str, data: &str) -> Option<serde_json::Value> {
    let fonts = fonts_dir()?;
    let dir = temp_dir(name);
    let html = r#"<style>body{margin:0}div{font-size:40px;white-space:nowrap;width:max-content}</style>
<div data-slot="shrink" data-fit-width="200"></div>
<div data-slot="grow" data-fit-width="600" data-fit-grow data-fit-max="60"></div>
<div data-slot="a" data-fit-group="g" data-fit-width="600" data-fit-height="50" data-fit-grow></div>
<div data-slot="b" data-fit-group="g"></div>
<div data-slot="empty" data-fit-group="h" data-fit-width="100"></div>
<div data-slot="member" data-fit-group="h"></div>"#;
    fs::write(dir.join("t.html"), html).unwrap();
    fs::write(dir.join("d.json"), data).unwrap();
    let output = sashigane(&[
        "check".into(),
        dir.join("t.html").display().to_string(),
        "-d".into(),
        dir.join("d.json").display().to_string(),
        "--viewport".into(),
        "800x400".into(),
        "--fonts".into(),
        fonts.display().to_string(),
        "--json".into(),
    ]);
    Some(parse_json(&output))
}

fn fit_size(report: &serde_json::Value, slot: &str) -> Option<u64> {
    report["fit"]
        .as_array()?
        .iter()
        .find(|f| f["slot"] == slot)?["size"]
        .as_u64()
}

#[test]
fn fit_shrinks_grows_and_shares_a_group_size() {
    let data = r#"{"shrink":"ABCDEFGHIJKLMNOP","grow":"AB","a":"AB","b":"ABCD","empty":"","member":"ABCDEFGH"}"#;
    let Some(report) = fit_report("fit", data) else {
        return;
    };
    assert!(fit_size(&report, "shrink").unwrap() < 40, "{report}");
    assert_eq!(fit_size(&report, "grow"), Some(60), "{report}");
    assert_eq!(fit_size(&report, "a"), fit_size(&report, "b"), "{report}");
    // An empty member with the box still sizes its non-empty group sibling.
    assert!(fit_size(&report, "member").unwrap() < 40, "{report}");
    assert!(fit_size(&report, "empty").is_none(), "{report}");
    // Two line boxes share the 50px group height.
    assert!(fit_size(&report, "a").unwrap() < 40, "{report}");
    assert_eq!(report["ok"], true, "{report}");
}

#[test]
fn fit_treats_zero_width_only_member_as_empty() {
    let data = r#"{"shrink":"AB","grow":"A","a":"AB","b":"AB","empty":"","member":"\u200b"}"#;
    let Some(report) = fit_report("fit-zwsp", data) else {
        return;
    };
    assert!(fit_size(&report, "member").is_none(), "{report}");
    assert!(fit_size(&report, "empty").is_none(), "{report}");
}

#[test]
fn fit_reports_text_that_cannot_fit() {
    let long = "ABCDEFGHIJ".repeat(20);
    let data = format!(r#"{{"shrink":"{long}","grow":"A","a":"A","b":""}}"#);
    let Some(report) = fit_report("fit-overflow", &data) else {
        return;
    };
    assert_eq!(report["ok"], false);
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "fit_overflow" && e["slot"] == "shrink"),
        "{report}"
    );
}

#[test]
fn fit_breaks_a_long_name_only_when_it_gets_bigger() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("break");
    let page = dir.join("a.html");
    fs::write(
        &page,
        r#"<style>body{margin:30px 0}div{white-space:pre;font-size:60px;line-height:1.5}</style>
<body><div data-slot="shop" data-fit-width="300" data-fit-height="180" data-fit-break></div></body>"#,
    )
    .unwrap();
    let size = |name: &str| {
        let data = dir.join("d.json");
        fs::write(&data, format!(r#"{{"shop":"{name}"}}"#)).unwrap();
        let out = sashigane(&[
            "check".into(),
            page.display().to_string(),
            "-d".into(),
            data.display().to_string(),
            "--viewport".into(),
            "400x240".into(),
            "--fonts".into(),
            fonts.display().to_string(),
            "--json".into(),
        ]);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json report");
        assert_eq!(report["ok"], true, "{report}");
        report["fit"][0]["size"].as_u64().unwrap()
    };
    // Unbroken, 20 letters in 300px would be tiny.
    assert!(size("ABCDEFGHIJ KLMNOPQRS") > 35);
    assert_eq!(size("AB"), 60);
}

#[test]
fn fit_fill_enlarges_short_text_but_never_shrinks_long_text() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("fill");
    let page = dir.join("a.html");
    fs::write(
        &page,
        r#"<style>body{margin:30px 0}div{white-space:nowrap;font-size:40px;line-height:1.5}</style>
<body><div data-slot="shop" data-fit-width="600" data-fit-fill="200" data-fit-max="64"></div></body>"#,
    )
    .unwrap();
    let size = |name: &str| {
        let data = dir.join("d.json");
        fs::write(&data, format!(r#"{{"shop":"{name}"}}"#)).unwrap();
        let out = sashigane(&[
            "check".into(),
            page.display().to_string(),
            "-d".into(),
            data.display().to_string(),
            "--viewport".into(),
            "700x240".into(),
            "--fonts".into(),
            fonts.display().to_string(),
            "--json".into(),
        ]);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json report");
        report["fit"][0]["size"].as_u64().unwrap()
    };
    assert_eq!(size("AB"), 64);
    assert_eq!(size("ABCDEFGHIJKLMN"), 40);
}

#[test]
fn fit_limit_changes_while_another_slot_is_filled() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("conditional");
    let page = dir.join("a.html");
    fs::write(
        &page,
        r#"<style>body{margin:30px 0}div{white-space:nowrap;font-size:40px;line-height:1.5}</style>
<body><div data-slot="shop" data-fit-width="600" data-fit-width--shop2="100"></div><div data-slot="shop2"></div></body>"#,
    )
    .unwrap();
    let size = |json: &str| {
        let data = dir.join("d.json");
        fs::write(&data, json).unwrap();
        let out = sashigane(&[
            "check".into(),
            page.display().to_string(),
            "-d".into(),
            data.display().to_string(),
            "--viewport".into(),
            "700x240".into(),
            "--fonts".into(),
            fonts.display().to_string(),
            "--json".into(),
        ]);
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json report");
        report["fit"][0]["size"].as_u64().unwrap()
    };
    assert_eq!(size(r#"{"shop":"ABCDEFGH","shop2":""}"#), 40);
    assert!(size(r#"{"shop":"ABCDEFGH","shop2":"x"}"#) < 30);
}

#[test]
fn converted_template_draws_like_each_of_its_layout_specs() {
    let Some(fonts) = fonts_dir() else {
        return;
    };
    let dir = temp_dir("layout-to-html");
    let text = |slot: &str, y: u32, size: u32, color: &str| {
        format!(
            r##"{{"type":"text","slot":"{slot}","x":300,"y":{y},"font_size":{size},"color":"{color}","stroke_width":3,"stroke_color":"#000"}}"##
        )
    };
    let spec = |elements: &[String]| {
        format!(
            r##"{{"viewport":[600,400],"font_family":"Noto Sans JP","background":"bg.png","elements":[{}]}}"##,
            elements.join(",")
        )
    };
    let states = [
        spec(&[
            text("date", 60, 40, "#fff"),
            text("line1", 250, 60, "#fff"),
        ]),
        spec(&[
            text("date", 60, 40, "#fff"),
            r##"{"type":"box","left":50,"top":150,"width":500,"height":200,"background":"linear-gradient(red, blue)","border":"3px solid #000","border_radius":15,"box_shadow":"4px 4px 0 0 #000"}"##
                .to_string(),
            text("line1", 210, 50, "#ff0"),
            text("line2", 300, 45, "#ff0"),
        ]),
    ];
    let data = [
        r#"{"date":"10/23","line1":"テスト"}"#,
        r#"{"date":"10/23","line1":"テスト","line2":"店舗"}"#,
    ];
    let mut args = vec!["layout-to-html".to_string()];
    for (i, state) in states.iter().enumerate() {
        let path = dir.join(format!("{i}.json"));
        fs::write(&path, state).unwrap();
        args.push(path.display().to_string());
    }
    let template = dir.join("t.html");
    args.extend(["-o".to_string(), template.display().to_string()]);
    assert!(sashigane(&args).status.success());

    let jobs: Vec<String> = states
        .iter()
        .zip(data)
        .enumerate()
        .flat_map(|(i, (state, data))| {
            let out = |kind: &str| dir.join(format!("{kind}{i}.png")).display().to_string();
            [
                format!(
                    r#"{{"spec":{state},"data":{data},"out":"{}"}}"#,
                    out("spec")
                ),
                format!(
                    r#"{{"template":"t.html","viewport":[600,400],"data":{data},"out":"{}"}}"#,
                    out("html")
                ),
            ]
        })
        .collect();
    let manifest = dir.join("manifest.json");
    fs::write(
        &manifest,
        format!(
            r#"{{"fonts":"{}","root":"{}","jobs":[{}]}}"#,
            fonts.display(),
            examples_dir().display(),
            jobs.join(",")
        ),
    )
    .unwrap();
    let output = sashigane(&["batch".to_string(), manifest.display().to_string()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let pixels = |name: String| image::open(dir.join(name)).unwrap().to_rgba8();
    for i in 0..states.len() {
        assert_eq!(
            pixels(format!("spec{i}.png")),
            pixels(format!("html{i}.png")),
            "state {i}"
        );
    }
    assert_ne!(pixels("html0.png".into()), pixels("html1.png".into()));
}

#[test]
fn image_slots_draw_the_images_named_in_the_data() {
    let dir = temp_dir("image-slots");
    fs::copy(examples_dir().join("bg.png"), dir.join("a.png")).expect("copy asset");
    let template = dir.join("t.html");
    fs::write(
        &template,
        r#"<body><img data-slot-src="one" style="width:40px;height:40px"><div data-slot-images="many" style="display:flex"></div></body>"#,
    )
    .expect("write template");
    let render = |name: &str, data: &str| {
        let data_path = dir.join(format!("{name}.json"));
        let out = dir.join(format!("{name}.png"));
        fs::write(&data_path, data).expect("write data");
        let output = sashigane(&[
            "render".to_string(),
            template.display().to_string(),
            "-d".to_string(),
            data_path.display().to_string(),
            "-o".to_string(),
            out.display().to_string(),
            "--viewport".to_string(),
            "200x100".to_string(),
        ]);
        (output, fs::read(out).unwrap_or_default())
    };

    let (_, empty) = render("empty", r#"{"one":"","many":""}"#);
    let (one_output, one) = render("one", r#"{"one":"a.png","many":""}"#);
    let (many_output, many) = render("many", r#"{"one":"","many":"x=a.png"}"#);
    assert!(one_output.status.success() && many_output.status.success());
    assert_ne!(one, empty);
    assert_ne!(many, empty);
    assert_eq!(
        render("missing", r#"{"one":"no.png","many":""}"#)
            .0
            .status
            .code(),
        Some(2)
    );
    let _ = fs::remove_dir_all(&dir);
}
