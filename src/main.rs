use sashigane::check::{self, CheckInput, CheckReport};
use sashigane::engine;
use sashigane::layout;
use sashigane::{Session, batch, default_root, diff, open_session, open_session_from_html};

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use serde::Serialize;


#[derive(Parser)]
#[command(
    name = "sashigane",
    version,
    about = "Render, check, and diff HTML/CSS image templates without a browser"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Render a template to PNG, JPEG, or WebP
    Render(RenderArgs),
    /// Render a JSON layout spec (shared layout across callers) to PNG, JPEG, or WebP
    Layout(LayoutArgs),
    /// Turn layout specs (the states of one design) into one HTML template
    LayoutToHtml(LayoutToHtmlArgs),
    /// Render many layout-spec or template jobs in one process, sharing fonts and running jobs in parallel
    Batch(BatchArgs),
    /// Check a template for missing slots, overflowing text, missing glyphs, and missing assets
    Check(CheckArgs),
    /// Compare a rendered template against a reference image
    Diff(DiffArgs),
}

#[derive(clap::Args)]
struct RenderArgs {
    template: PathBuf,
    /// JSON object file with slot values, or "-" for stdin
    #[arg(short = 'd', long = "data")]
    data: String,
    /// Output image path
    #[arg(short = 'o', long = "out")]
    out: PathBuf,
    /// Canvas size as WxH, e.g. 1200x630
    #[arg(long)]
    viewport: String,
    /// Output format: png, jpeg, or webp (default: from the output extension)
    #[arg(long)]
    format: Option<String>,
    /// Quality for jpeg/webp (0-100)
    #[arg(long, default_value_t = 90)]
    quality: u8,
    /// Max file size in bytes for jpeg; lowers quality until it fits (stops at quality 35)
    #[arg(long)]
    max_bytes: Option<u64>,
    /// Directory of font files to register
    #[arg(long)]
    fonts: Option<PathBuf>,
    /// Base directory for relative asset paths (default: the template's directory)
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(clap::Args)]
struct LayoutArgs {
    /// JSON layout spec file
    spec: PathBuf,
    #[arg(short = 'd', long = "data")]
    data: String,
    #[arg(short = 'o', long = "out")]
    out: PathBuf,
    /// Output format: png, jpeg, or webp (default: from the output extension)
    #[arg(long)]
    format: Option<String>,
    /// Quality for jpeg/webp (0-100)
    #[arg(long, default_value_t = 90)]
    quality: u8,
    /// Max file size in bytes for jpeg; lowers quality until it fits (stops at quality 35)
    #[arg(long)]
    max_bytes: Option<u64>,
    /// Directory of font files to register
    #[arg(long)]
    fonts: Option<PathBuf>,
    /// Base directory for relative asset paths (default: the spec's directory)
    #[arg(long)]
    root: Option<PathBuf>,
}

#[derive(clap::Args)]
struct LayoutToHtmlArgs {
    /// JSON layout spec files, one per state
    #[arg(required = true)]
    specs: Vec<PathBuf>,
    /// Output HTML path
    #[arg(short = 'o', long = "out")]
    out: PathBuf,
}

#[derive(clap::Args)]
struct BatchArgs {
    /// JSON batch manifest file
    manifest: PathBuf,
    /// Emit the result report as JSON
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct CheckArgs {
    template: PathBuf,
    #[arg(short = 'd', long = "data")]
    data: String,
    #[arg(long)]
    viewport: String,
    #[arg(long)]
    fonts: Option<PathBuf>,
    #[arg(long)]
    root: Option<PathBuf>,
    /// Emit the report as JSON
    #[arg(long)]
    json: bool,
    /// Warn about font sizes below this value in px
    #[arg(long, default_value_t = 12.0)]
    min_font_size: f32,
}

#[derive(clap::Args)]
struct DiffArgs {
    template: PathBuf,
    #[arg(short = 'd', long = "data")]
    data: String,
    #[arg(long)]
    viewport: String,
    #[arg(long)]
    fonts: Option<PathBuf>,
    #[arg(long)]
    root: Option<PathBuf>,
    /// Reference image to compare against
    #[arg(long = "ref")]
    reference: PathBuf,
    /// Write a diff image here (differences in red, matches dimmed)
    #[arg(long)]
    out: Option<PathBuf>,
    /// Maximum allowed ratio of differing pixels (0.0-1.0)
    #[arg(long, default_value_t = 0.01)]
    threshold: f64,
    #[arg(long)]
    json: bool,
}


fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = match run(cli) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("sashigane: {message}");
            2
        }
    };
    ExitCode::from(code)
}

fn run(cli: Cli) -> Result<u8, String> {
    match cli.command {
        Commands::Render(args) => run_render(args),
        Commands::Layout(args) => run_layout(args),
        Commands::LayoutToHtml(args) => run_layout_to_html(args),
        Commands::Batch(args) => run_batch_command(args),
        Commands::Check(args) => run_check_command(args),
        Commands::Diff(args) => run_diff(args),
    }
}

fn write_session_output(
    session: &Session,
    out: &Path,
    format: Option<&str>,
    quality: u8,
    max_bytes: Option<u64>,
) -> Result<(), String> {
    if !session.resolved.issues.is_empty() {
        let messages: Vec<String> = session
            .resolved
            .issues
            .iter()
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect();
        return Err(format!(
            "cannot render with missing assets:\n  {}",
            messages.join("\n  ")
        ));
    }

    let bitmap = engine::render_bitmap(&session.prepared, &session.resolved.images)?;
    let output_format = engine::output_format(format, out, quality)?;
    engine::write_bitmap(&bitmap, out, output_format, max_bytes)
}

fn run_render(args: RenderArgs) -> Result<u8, String> {
    let session = open_session(
        &args.template,
        &args.data,
        &args.viewport,
        args.fonts.as_deref(),
        args.root.as_deref(),
    )?;
    write_session_output(
        &session,
        &args.out,
        args.format.as_deref(),
        args.quality,
        args.max_bytes,
    )?;
    Ok(0)
}

fn read_spec(path: &Path) -> Result<layout::LayoutSpec, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("cannot read layout spec {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("layout spec is not valid JSON: {e}"))
}

fn run_layout_to_html(args: LayoutToHtmlArgs) -> Result<u8, String> {
    let specs = args
        .specs
        .iter()
        .map(|p| read_spec(p))
        .collect::<Result<Vec<_>, _>>()?;
    let html = layout::build_template(&specs)?;
    fs::write(&args.out, html).map_err(|e| format!("cannot write {}: {e}", args.out.display()))?;
    Ok(0)
}

fn run_layout(args: LayoutArgs) -> Result<u8, String> {
    let spec = read_spec(&args.spec)?;
    let viewport = spec.viewport;
    let html = layout::build_html(&spec)?;

    let root = args
        .root
        .clone()
        .unwrap_or_else(|| default_root(&args.spec));
    let session = open_session_from_html(
        html,
        &args.data,
        (viewport[0], viewport[1]),
        args.fonts.as_deref(),
        root,
    )?;
    write_session_output(
        &session,
        &args.out,
        args.format.as_deref(),
        args.quality,
        args.max_bytes,
    )?;
    Ok(0)
}

fn run_batch_command(args: BatchArgs) -> Result<u8, String> {
    let report = batch::run(&args.manifest)?;
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|e| format!("cannot encode JSON: {e}"))?
        );
    } else {
        for result in &report.results {
            if result.ok {
                let kb = result.bytes.unwrap_or(0) as f64 / 1024.0;
                println!("ok   {} ({kb:.1} KB)", result.out);
            } else {
                println!(
                    "fail {}: {}",
                    result.out,
                    result.error.as_deref().unwrap_or("unknown error")
                );
            }
        }
        println!(
            "batch: {} ok, {} failed, {} ms",
            report.succeeded, report.failed, report.elapsed_ms
        );
    }
    Ok(if report.ok { 0 } else { 1 })
}

fn run_check_command(args: CheckArgs) -> Result<u8, String> {
    let started = Instant::now();
    let session = open_session(
        &args.template,
        &args.data,
        &args.viewport,
        args.fonts.as_deref(),
        args.root.as_deref(),
    )?;

    let report = check::run_check(CheckInput {
        template_name: args.template.to_string_lossy().as_ref(),
        substitution: &session.substitution,
        prepared: &session.prepared,
        resolved: &session.resolved,
        min_font_size: args.min_font_size,
        elapsed_ms: started.elapsed().as_millis(),
        fit: &session.fit,
    })?;

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|e| format!("cannot encode JSON: {e}"))?
        );
    } else {
        print_check_human(&report);
    }

    Ok(if report.ok { 0 } else { 1 })
}

#[derive(Serialize)]
struct DiffOutput {
    ok: bool,
    ratio: f64,
    threshold: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<String>,
}

fn run_diff(args: DiffArgs) -> Result<u8, String> {
    if !(0.0..=1.0).contains(&args.threshold) {
        return Err("--threshold must be between 0.0 and 1.0".to_string());
    }

    let session = open_session(
        &args.template,
        &args.data,
        &args.viewport,
        args.fonts.as_deref(),
        args.root.as_deref(),
    )?;
    if !session.resolved.issues.is_empty() {
        let messages: Vec<String> = session
            .resolved
            .issues
            .iter()
            .map(|issue| format!("{}: {}", issue.code, issue.message))
            .collect();
        return Err(format!(
            "cannot render with missing assets:\n  {}",
            messages.join("\n  ")
        ));
    }

    let bitmap = engine::render_bitmap(&session.prepared, &session.resolved.images)?;
    let comparison = diff::compare(&bitmap, &args.reference)?;
    if let Some(out) = &args.out {
        diff::save_diff(&comparison.diff_image, out)?;
    }

    let ok = comparison.ratio <= args.threshold;
    let output = DiffOutput {
        ok,
        ratio: comparison.ratio,
        threshold: args.threshold,
        diff: args.out.as_ref().map(|p| p.display().to_string()),
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&output)
                .map_err(|e| format!("cannot encode JSON: {e}"))?
        );
    } else {
        println!(
            "diff: {:.2}% (threshold {:.2}%) {}",
            comparison.ratio * 100.0,
            args.threshold * 100.0,
            if ok { "OK" } else { "NG" }
        );
    }

    Ok(if ok { 0 } else { 1 })
}

fn print_check_human(report: &CheckReport) {
    for issue in &report.errors {
        let slot = issue
            .slot
            .as_ref()
            .map(|slot| format!(" slot={slot}"))
            .unwrap_or_default();
        println!("error[{}]{}: {}", issue.code, slot, issue.message);
    }
    for issue in &report.warnings {
        let slot = issue
            .slot
            .as_ref()
            .map(|slot| format!(" slot={slot}"))
            .unwrap_or_default();
        println!("warn[{}]{}: {}", issue.code, slot, issue.message);
    }
    println!(
        "check: {} ({} errors, {} warnings)",
        if report.ok { "OK" } else { "NG" },
        report.errors.len(),
        report.warnings.len()
    );
}

