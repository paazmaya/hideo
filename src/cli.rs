//! Command line interface: clap definitions for `hideo` and its subcommands.
//!
//! Parsing only happens here; behaviour lives in [`crate::app`]. The `///` comments on
//! fields double as `--help` text.

use camino::Utf8PathBuf;
use clap::{Parser, Subcommand, ValueEnum};

/// Top-level arguments shared by every subcommand.
#[derive(Debug, Parser)]
#[command(
    name = "hideo",
    version,
    about = "Build PDF books from Markdown",
    long_about = "Build one accessible PDF book per tier folder from Markdown pages and images.

The Typst compiler and sekien, merman, and mermaid-rs Mermaid renderers are embedded; external renderers remain optional.",
    after_help = "EXIT CODES:
  0  success
  1  content or build error (the message names the page and line)
  2  usage or configuration error

ENVIRONMENT:
  SOURCE_DATE_EPOCH  seconds since the Unix epoch (UTC) used as the PDF timestamp, for
                     reproducible builds; default 946684800 (2000-01-01T00:00:00Z)"
)]
pub struct Cli {
    /// Minimum message level to display
    #[arg(
        long,
        value_name = "LEVEL",
        value_enum,
        global = true,
        conflicts_with_all = ["quiet", "verbose"]
    )]
    pub verbosity: Option<Verbosity>,

    /// Suppress warnings (equivalent to --verbosity error)
    #[arg(
        short,
        long,
        global = true,
        conflicts_with_all = ["verbose", "verbosity"]
    )]
    pub quiet: bool,

    /// Verbose logging (equivalent to --verbosity debug)
    #[arg(
        short,
        long,
        global = true,
        conflicts_with_all = ["quiet", "verbosity"]
    )]
    pub verbose: bool,

    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// The `hideo` subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Build PDF books from Markdown source
    Build(BuildArgs),
    /// Validate source without writing PDF
    Check(CheckArgs),
    /// List pages in PDF order
    List(ListArgs),
    /// Write the complete example hideo.toml
    Init(InitArgs),
}

/// Arguments of `hideo build`.
#[derive(Debug, Clone, clap::Args)]
pub struct BuildArgs {
    /// Tier folders to build (default: all from config)
    #[arg(value_name = "TIER")]
    pub tiers: Vec<String>,

    /// Source folder containing hideo.toml and tier folders
    #[arg(short, long, value_name = "DIR", default_value = ".")]
    pub input: Utf8PathBuf,

    /// Output folder
    #[arg(short, long, value_name = "DIR", default_value = "pdf-output")]
    pub output: Utf8PathBuf,

    /// Config file (default: hideo.toml in the source folder)
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<Utf8PathBuf>,

    /// Diagram backend; overrides diagrams.backend
    #[arg(long, value_name = "BACKEND", value_enum)]
    pub diagrams: Option<DiagramBackend>,

    /// External diagram renderer executable; overrides diagrams.command
    #[arg(long, value_name = "COMMAND")]
    pub diagram_command: Option<String>,

    /// Write the generated Typst source per tier to this directory (for debugging)
    #[arg(long, value_name = "DIR")]
    pub keep_typst: Option<Utf8PathBuf>,

    /// Exit with error if any internal link is unresolved
    #[arg(long)]
    pub deny_unresolved: bool,

    /// Worker threads; must be at least 1 (default: logical cores)
    #[arg(long, value_name = "N")]
    pub jobs: Option<usize>,
}

/// Arguments of `hideo check`.
#[derive(Debug, Clone, clap::Args)]
pub struct CheckArgs {
    /// Tier folders to check (default: all from config)
    #[arg(value_name = "TIER")]
    pub tiers: Vec<String>,

    /// Source folder
    #[arg(short, long, value_name = "DIR", default_value = ".")]
    pub input: Utf8PathBuf,

    /// Config file (default: hideo.toml in the source folder)
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<Utf8PathBuf>,

    /// Report format
    #[arg(long, value_name = "FORMAT", value_enum, default_value = "text")]
    pub format: ReportFormat,
}

/// Arguments of `hideo list`.
#[derive(Debug, Clone, clap::Args)]
pub struct ListArgs {
    /// Tier folders to list (default: all from config)
    #[arg(value_name = "TIER")]
    pub tiers: Vec<String>,

    /// Source folder
    #[arg(short, long, value_name = "DIR", default_value = ".")]
    pub input: Utf8PathBuf,

    /// Config file (default: hideo.toml in the source folder)
    #[arg(short, long, value_name = "FILE")]
    pub config: Option<Utf8PathBuf>,

    /// Output format
    #[arg(long, value_name = "FORMAT", value_enum, default_value = "text")]
    pub format: ReportFormat,
}

/// Arguments of `hideo init`.
#[derive(Debug, Clone, clap::Args)]
pub struct InitArgs {
    /// Configuration file to create
    #[arg(short, long, value_name = "FILE", default_value = "hideo.toml")]
    pub output: Utf8PathBuf,

    /// Replace an existing configuration file
    #[arg(long)]
    pub force: bool,
}

/// Diagram rendering backend; mirrors `[diagrams] backend` in `hideo.toml`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DiagramBackend {
    /// In-process WebView renderer with bundled Mermaid.js.
    Sekien,
    /// Pure-Rust in-process renderer.
    Merman,
    /// Pure-Rust in-process renderer (`mermaid-rs-renderer`).
    MermaidRs,
    /// An external `mmdc`-compatible command.
    External,
    /// Show Mermaid sources as code blocks instead of rendering.
    Off,
}

/// Minimum level of messages to display; ordered from quietest to most verbose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, ValueEnum)]
pub enum Verbosity {
    /// Only errors.
    Error,
    /// Errors and warnings.
    Warning,
    /// Errors, warnings and progress information (default).
    Info,
    /// Everything, including debug diagnostics.
    Debug,
}

impl Verbosity {
    /// Whether this level shows messages of `level` or more severe.
    pub fn includes(self, level: Self) -> bool {
        self >= level
    }
}

/// Output format of `hideo check --format` and `hideo list --format`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReportFormat {
    /// Human-readable text.
    Text,
    /// Machine-readable JSON.
    Json,
}
